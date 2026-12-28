/**
 * Keeps settings rows to the fixed sizes in src/App.css (.row-1 is 44px, .row-2
 * is 52px, .row-3 is 68px). Reads every .tsx under src/components and fails when:
 *
 * - a class list holds min-h-11 or min-h-[44px] (a row that grows with its
 *   content), unless its element is marked data-row-size="free" or it is the
 *   free branch in SettingContainer;
 * - an element has row-1, row-2 or row-3 but no data-row-size, or one that names the
 *   other size;
 * - an element with one of them also sets a vertical padding (py-, pt-,
 *   pb-) or a height (h-, min-h-) that would fight the fixed height.
 *
 * tests/row_sizes.spec.ts measures the rendered rows; this one is quick and
 * needs no browser.
 *
 * Run: bun scripts/check-row-sizes.ts
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

const ROOT = "src/components";

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return files(path);
    return path.endsWith(".tsx") ? [path] : [];
  });
}

interface Tag {
  start: number;
  end: number;
  text: string;
}

/** Every JSX opening tag: from "<Name" to its closing ">" outside braces and strings. */
function tags(src: string): Tag[] {
  const out: Tag[] = [];
  const open = /<[A-Za-z][\w.]*/g;
  for (let m = open.exec(src); m; m = open.exec(src)) {
    const before = src[m.index - 1] ?? " ";
    if (/[\w\])]/.test(before)) continue; // a generic such as useState<T>
    let i = m.index + m[0].length;
    let depth = 0;
    let quote = "";
    for (; i < src.length; i++) {
      const c = src[i];
      if (quote) {
        if (c === "\\") i++;
        else if (c === quote) quote = "";
        continue;
      }
      if (c === '"' || c === "'" || c === "`") quote = c;
      else if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) break;
    }
    out.push({ start: m.index, end: i, text: src.slice(m.index, i + 1) });
  }
  return out;
}

const lineOf = (src: string, index: number) =>
  src.slice(0, index).split("\n").length;

const problems: string[] = [];
const MIN_H = /min-h-11|min-h-\[44px\]/g;
const ROW = /(?<![\w-])row-([123])(?![\w-])/g;

for (const file of files(ROOT)) {
  const src = readFileSync(file, "utf8");
  const all = tags(src);
  // Only the innermost tag around a position counts.
  const around = (index: number) =>
    all
      .filter((t) => t.start <= index && index <= t.end)
      .sort((a, b) => b.start - a.start)[0];

  for (const m of src.matchAll(MIN_H)) {
    const tag = around(m.index);
    if (tag && /data-row-size="free"/.test(tag.text)) continue;
    const line = src.split("\n")[lineOf(src, m.index) - 1];
    if (file.endsWith("SettingContainer.tsx") && line.includes('"free"'))
      continue;
    problems.push(
      `${file}:${lineOf(src, m.index)}: min-h-11 lets a row grow; use row-1, row-2 or row-3 (or data-row-size="free")`,
    );
  }

  for (const tag of all) {
    const classes = [...tag.text.matchAll(ROW)].map((m) => m[1]);
    if (classes.length === 0) continue;
    const line = lineOf(src, tag.start);
    const attr = tag.text.match(/data-row-size=(?:"(\w+)"|\{)/);
    if (!attr) {
      problems.push(`${file}:${line}: row-${classes[0]} without data-row-size`);
    } else if (attr[1] && !classes.includes(attr[1])) {
      problems.push(
        `${file}:${line}: data-row-size="${attr[1]}" but the class is row-${classes[0]}`,
      );
    }
    // The class list is everything inside className=...
    const cls = tag.text.match(/className=(\{`[^`]*`\}|"[^"]*"|\{"[^"]*"\})/);
    if (!cls) continue;
    for (const token of cls[1].split(/[\s"'`{}]+/)) {
      if (/^(py|pt|pb|h|min-h)-/.test(token))
        problems.push(
          `${file}:${line}: ${token} fights the fixed height of row-${classes[0]}`,
        );
    }
  }
}

if (problems.length > 0) {
  console.error(problems.join("\n"));
  console.error(`\n${problems.length} row size problem(s). See src/App.css.`);
  process.exit(1);
}
console.log("Settings rows use only the fixed sizes.");
