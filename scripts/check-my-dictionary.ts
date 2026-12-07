// Local-only owner check. Reads the installed app's settings_store.json
// read-only and reports Dictionary conflicts and "heard as" phrases that only
// fire When Unsure. Prints the words to the terminal only; it writes nothing
// and does not run in CI.
//
//   bun run check:my-dictionary                 words, ids and counts
//   bun run check:my-dictionary -- --counts-only   ids and counts, no words
//   GW_SETTINGS_STORE=/path/to/settings_store.json bun run check:my-dictionary
//
// The matching rules mirror src-tauri/src/settings/dictionary_rules.rs and
// WordAlias::replace_for in dictionary.rs.

import { existsSync, readFileSync } from "node:fs";
import { homedir, platform } from "node:os";
import { join } from "node:path";

// A High word's "heard as" phrases always replace, whatever the entry says.
const HIGH_ALIASES_ALWAYS_REPLACE = true;

const IDENTIFIER = "app.ghostwriter.desktop";

type Priority = "high" | "medium" | "low";

interface Alias {
  word: string;
  heard?: string[];
  replace?: "always" | "when_unsure" | null;
}

interface Settings {
  custom_words?: string[];
  word_aliases?: Alias[];
  dictionary_meta?: { word: string; priority?: Priority | null }[];
  dictionary_folders?: { words?: string[]; priority?: Priority | null }[];
}

function storePath(): string {
  const override = process.env.GW_SETTINGS_STORE;
  if (override) return override;
  switch (platform()) {
    case "darwin":
      return join(
        homedir(),
        "Library",
        "Application Support",
        IDENTIFIER,
        "settings_store.json",
      );
    case "win32":
      return join(
        process.env.APPDATA ?? join(homedir(), "AppData", "Roaming"),
        IDENTIFIER,
        "settings_store.json",
      );
    default:
      return join(
        process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share"),
        IDENTIFIER,
        "settings_store.json",
      );
  }
}

const phraseKey = (text: string) =>
  text.split(/\s+/).filter(Boolean).join(" ").toLowerCase();
const wordKey = (word: string) => word.replace(/[\s-]/gu, "").toLowerCase();
const matchKey = (word: string) =>
  word.replace(/[^\p{L}\p{N}]/gu, "").toLowerCase();

const commonWords = new Set(
  readFileSync(
    join(
      import.meta.dir,
      "..",
      "src-tauri",
      "src",
      "audio_toolkit",
      "common_english_words.txt",
    ),
    "utf8",
  )
    .split("\n")
    .map((w) => w.trim())
    .filter(Boolean),
);

// Mirrors audio_toolkit::is_everyday_phrase.
function isEveryday(phrase: string): boolean {
  const keys = phrase
    .split(/[\s-]+/u)
    .map(matchKey)
    .filter(Boolean);
  return (
    keys.length >= 1 &&
    keys.length <= 2 &&
    keys.every((k) => [...k].length > 1 && commonWords.has(k))
  );
}

const path = storePath();
if (!existsSync(path)) {
  console.error(
    `No settings store at ${path}. Set GW_SETTINGS_STORE to a settings_store.json.`,
  );
  process.exit(2);
}
const raw = JSON.parse(readFileSync(path, "utf8")) as {
  settings?: Settings;
} & Settings;
const settings: Settings = raw.settings ?? raw;
const countsOnly = process.argv.includes("--counts-only");
const show = (text: string) => (countsOnly ? "(hidden)" : JSON.stringify(text));

const customWords = settings.custom_words ?? [];
const aliases = settings.word_aliases ?? [];
const meta = settings.dictionary_meta ?? [];
const folders = settings.dictionary_folders ?? [];

function priorityOf(word: string): Priority {
  const own = meta.find((m) => phraseKey(m.word) === phraseKey(word))?.priority;
  if (own) return own;
  const folder = folders.find((f) =>
    (f.words ?? []).some((w) => phraseKey(w) === phraseKey(word)),
  )?.priority;
  return folder ?? "medium";
}

const entryWords: string[] = [];
for (const word of [...customWords, ...aliases.map((a) => a.word)].map((w) =>
  w.trim(),
)) {
  if (word && !entryWords.some((w) => phraseKey(w) === phraseKey(word)))
    entryWords.push(word);
}

interface Conflict {
  kind: "heard-is-word" | "same-word";
  a: string;
  b: string;
  heard?: string;
}
const conflicts: Conflict[] = [];
const seen = new Set<string>();
const addConflict = (c: Conflict) => {
  const id =
    c.kind === "heard-is-word"
      ? `h|${phraseKey(c.a)}|${phraseKey(c.b)}|${phraseKey(c.heard ?? "")}`
      : `s|${[phraseKey(c.a), phraseKey(c.b)].sort().join("|")}`;
  if (!seen.has(id)) {
    seen.add(id);
    conflicts.push(c);
  }
};
for (const alias of aliases) {
  for (const heard of alias.heard ?? []) {
    for (const word of entryWords) {
      if (
        phraseKey(word) !== phraseKey(alias.word) &&
        phraseKey(word) === phraseKey(heard)
      ) {
        addConflict({
          kind: "heard-is-word",
          a: alias.word.trim(),
          b: word,
          heard: heard.trim(),
        });
      }
    }
  }
}
entryWords.forEach((a, i) => {
  for (const b of entryWords.slice(i + 1)) {
    if (wordKey(a) && wordKey(a) === wordKey(b))
      addConflict({ kind: "same-word", a, b });
  }
});

interface Unsure {
  word: string;
  heard: string;
  why: string;
}
const unsureOnly: Unsure[] = [];
let total = 0;
for (const alias of aliases) {
  for (const heard of alias.heard ?? []) {
    total += 1;
    if (HIGH_ALIASES_ALWAYS_REPLACE && priorityOf(alias.word) === "high")
      continue;
    if (alias.replace === "always") continue;
    if (alias.replace === "when_unsure")
      unsureOnly.push({ word: alias.word, heard, why: "set to When Unsure" });
    else if (isEveryday(heard))
      unsureOnly.push({
        word: alias.word,
        heard,
        why: "everyday phrase, so it waits for doubt",
      });
  }
}

const rank = { high: 0, medium: 1, low: 2 } as const;
console.log(`Settings store: ${path} (read only)`);
console.log(
  `Entries: ${entryWords.length}, aliases: ${aliases.length}, heard phrases: ${total}, ` +
    `High: ${entryWords.filter((w) => priorityOf(w) === "high").length}, Low: ${entryWords.filter((w) => priorityOf(w) === "low").length}`,
);
console.log(`\nConflicts: ${conflicts.length}`);
conflicts.forEach((c, i) => {
  const id = `C${i + 1}`;
  const winner = rank[priorityOf(c.a)] <= rank[priorityOf(c.b)] ? c.a : c.b;
  if (c.kind === "heard-is-word") {
    console.log(
      `  ${id} heard-is-word: ${show(c.a)} hears ${show(c.heard ?? "")}, which is the word ${show(c.b)} (${priorityOf(c.a)} vs ${priorityOf(c.b)})`,
    );
  } else {
    console.log(
      `  ${id} same-word: ${show(c.a)} and ${show(c.b)} differ only by case, space or hyphen; ${show(winner)} wins`,
    );
  }
});
console.log(
  `\nHeard phrases that only fire When Unsure: ${unsureOnly.length} of ${total}`,
);
unsureOnly.forEach((u, i) => {
  console.log(`  U${i + 1} ${show(u.heard)} -> ${show(u.word)} (${u.why})`);
});
process.exit(conflicts.length > 0 ? 1 : 0);
