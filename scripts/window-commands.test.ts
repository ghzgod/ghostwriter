import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const read = (path: string) => readFileSync(join(root, path), "utf8");
const snake = (name: string) =>
  name.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`);

const rust = read("src-tauri/src/lib.rs");
const bindings = read("src/bindings.ts");

/** What `window_may_call` lets a window run. */
function allowed(label: string): string[] {
  const list = rust.match(new RegExp(`"${label}" => &\\[([^\\]]*)\\]`));
  return [...(list?.[1] ?? "").matchAll(/"(\w+)"/g)].map((hit) => hit[1]);
}

for (const [label, folder, stores] of [
  ["recording_overlay", "src/overlay", []],
  ["unsure_question", "src/unsure", []],
  // The shared stores load these for every window that uses them.
  [
    "tray_popover",
    "src/popover",
    ["getActiveNotices", "getAvailableModels", "changeAutostartSetting"],
  ],
] as const) {
  test(`${label} may run every command it uses`, () => {
    const used = readdirSync(join(root, folder))
      .filter((file) => /\.tsx?$/.test(file))
      .flatMap((file) => [
        ...read(`${folder}/${file}`).matchAll(/\bcommands\s*\.\s*(\w+)/g),
      ])
      .map((hit) => hit[1]);
    expect(used.length).toBeGreaterThan(0);
    // The theme and the language come from the settings.
    const needed = new Set(["getAppSettings", ...stores, ...used].map(snake));
    const list = allowed(label);
    expect([...needed].filter((name) => !list.includes(name))).toEqual([]);
    expect(list.filter((name) => !bindings.includes(`"${name}"`))).toEqual([]);
  });
}
