/**
 * Every icon in the settings window draws at one size: 16px, on the 24-unit
 * grid lucide uses. The Playwright check (tests/icon_sizes.spec.ts) measures
 * what renders on each page; this one reads the source, so an icon on a
 * screen the browser never opens (a download in progress, a sub-page, a
 * folder row) is held to the same size.
 *
 * Run: bun scripts/check-icon-sizes.ts
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const ROOT = join(import.meta.dir, "..");
const SCAN = ["src/App.tsx", "src/components"];
/** Not the settings window: first run has its own illustrations. */
const SKIP_DIRS = ["src/components/onboarding"];
/**
 * Not icons: the Ghostwriter mark and its tray drawing, badges that are a
 * filled circle holding a smaller glyph, a flag stand-in, a radio dot and a
 * progress ring are drawn to their own sizes.
 */
const NOT_ICONS = new Set([
  "src/components/icons/GhostIcon.tsx",
  "src/components/icons/TrayIcon.tsx",
  "src/components/settings/splash/SplashPage.tsx",
  "src/components/icons/NoticeBadgeIcon.tsx",
  "src/components/shared/DoneMark.tsx",
  "src/components/shared/DownloadMark.tsx",
  "src/components/shared/LanguageFlag.tsx",
  "src/components/shared/ProgressRing.tsx",
  "src/components/ui/Radio.tsx",
]);

const files = (path: string): string[] => {
  const abs = join(ROOT, path);
  if (statSync(abs).isFile()) return path.endsWith(".tsx") ? [path] : [];
  if (SKIP_DIRS.includes(path)) return [];
  return readdirSync(abs).flatMap((name) => files(`${path}/${name}`));
};

/** The opening tag that starts at `at`, braces and strings included. */
const openingTag = (src: string, at: number): string => {
  let depth = 0;
  let quote = "";
  for (let i = at + 1; i < src.length; i++) {
    const c = src[i];
    if (quote) {
      if (c === quote) quote = "";
    } else if (c === '"' || c === "'" || c === "`") quote = c;
    else if (c === "{") depth++;
    else if (c === "}") depth--;
    else if (c === ">" && depth === 0) return src.slice(at, i + 1);
  }
  return src.slice(at);
};

const lucideNames = (src: string): string[] => {
  const m = src.match(/import\s*\{([^}]*)\}\s*from\s*"lucide-react"/);
  if (!m) return [];
  return m[1]
    .split(",")
    .map(
      (s) =>
        s
          .trim()
          .split(/\s+as\s+/)
          .pop() ?? "",
    )
    .filter((s) => /^[A-Z]/.test(s) && !/^Lucide/.test(s));
};

const problems: string[] = [];
let checked = 0;

for (const file of SCAN.flatMap(files)) {
  if (NOT_ICONS.has(file)) continue;
  const src = readFileSync(join(ROOT, file), "utf8");
  const names = lucideNames(src);
  const tag = new RegExp(`<(svg|${names.join("|") || "\\b_none_"})\\b`, "g");
  for (const m of src.matchAll(tag)) {
    const text = openingTag(src, m.index ?? 0);
    const line = src.slice(0, m.index).split("\n").length;
    const where = `${relative(ROOT, join(ROOT, file))}:${line}`;
    const say = (what: string) => problems.push(`${where} <${m[1]}>: ${what}`);
    checked++;

    const size = text.match(/\bsize=\{?"?(\d+(?:\.\d+)?)/);
    if (size && size[1] !== "16") say(`size ${size[1]}, should be 16`);
    for (const [, attr, v] of text.matchAll(/\b(width|height)=\{?"?(\d+)/g))
      if (v !== "16") say(`${attr} ${v}, should be 16`);
    const cls = text.match(
      /\b(?:size|w|h)-(?:\[\d+px\]|\d+(?:\.\d+)?)(?=[\s"'`])/g,
    );
    for (const c of cls ?? [])
      if (!/^(size|w|h)-4$/.test(c)) say(`class ${c}, should be size-4`);
    if (m[1] !== "svg" && !size && !cls && !/\bwidth=/.test(text))
      say("no size given, so lucide draws it at 24px; give it size={16}");
    if (m[1] === "svg") {
      const box = text.match(/viewBox="([^"]+)"/);
      if (box && box[1] !== "0 0 24 24")
        say(`viewBox "${box[1]}", should be "0 0 24 24"`);
    }
  }
}

if (checked < 20) {
  console.error(
    `Only ${checked} icons found; the scan is looking in the wrong place.`,
  );
  process.exit(1);
}
if (problems.length) {
  console.error(
    `Icons not drawn at 16px on the 24-unit grid:\n${problems.join("\n")}`,
  );
  process.exit(1);
}
console.log(`${checked} icons, all 16px on the 24-unit grid.`);
