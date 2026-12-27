import type {
  AliasReplace,
  DictionaryFolder,
  LearnedEntry,
  LearnStage,
  WordAlias,
  WordMeta,
  WordOrigin,
  WordPriority,
} from "@/bindings";

export interface DictionaryLists {
  custom_words: string[];
  word_aliases: WordAlias[];
}

/** What Ghostwriter has learned about one word from the user's answers. */
export interface LearnedSummary {
  /** The furthest stage any of its phrases has reached. */
  stage: LearnStage;
  confirmed: number;
  rejected: number;
  mics: string[];
  apps: string[];
  /** Every learned (heard, meant) pair, so deleting the word can forget them. */
  pairs: { heard: string; meant: string }[];
}

export interface DictionaryEntry {
  word: string;
  heard: string[];
  /** The chosen mode; null means decided from the phrases. */
  replace: AliasReplace | null;
  /** Words one of which must be in the sentence; absent means any. */
  onlyWith?: string[];
  /** Present when the word was learned from answers to the pop-up. */
  learned?: LearnedSummary;
  /** The priority in force: the word's own, else its folder's, else Medium. */
  priority: WordPriority;
  /** The word's own priority; null means it follows its folder. */
  ownPriority: WordPriority | null;
  /** Where the entry came from; absent when that was not recorded. */
  origin?: WordOrigin;
  /** When it was added, in milliseconds since the epoch. */
  addedAt?: number;
}

export const PRIORITIES: WordPriority[] = ["high", "medium", "low"];

/** High sorts before Medium before Low. */
export const priorityRank = (priority: WordPriority): number =>
  PRIORITIES.indexOf(priority);

const STAGE_RANK: Record<LearnStage, number> = { Ask: 0, Suggest: 1, Auto: 2 };

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** Trims, drops characters that break matching, and folds runs of spaces. An
 * apostrophe inside a word ("can't") is part of its spelling. */
export const normalizeWord = (word: string) =>
  word
    .replace(/[<>"]|(?<![\p{L}\p{N}])'|'(?![\p{L}\p{N}])/gu, "")
    .replace(/\s+/g, " ")
    .trim();

const tidy = (phrase: string) => phrase.replace(/\s+/g, " ").trim();

// The comma of a number ("1,000") parts nothing.
const COMMA = /(?<!\p{Nd}),|,(?!\p{Nd})/u;
const atCommas = (text: string) => text.split(COMMA).map(tidy);

/** How many of `pieces` each phrase of `known` still in its place takes up, by
 * the piece it starts at: "ready, set, ready, set" is "ready", "set" and
 * "ready, set" when that is what the field was filled with. */
const stillThere = (pieces: string[], known: string[]): Map<number, number> => {
  const phrases = known.map(atCommas);
  const at = (n: number, from: number) =>
    phrases[n].every((part, i) => same(part, pieces[from + i] ?? ""));
  // covered[from][n]: the most pieces from there on that the phrases from the
  // nth on, in their order, take up.
  const covered = Array.from({ length: pieces.length + 1 }, () =>
    new Array<number>(known.length + 1).fill(0),
  );
  const taken = (from: number, n: number) =>
    from + phrases[n].length <= pieces.length && at(n, from)
      ? phrases[n].length + covered[from + phrases[n].length][n + 1]
      : 0;
  for (let from = pieces.length - 1; from >= 0; from--)
    for (let n = known.length - 1; n >= 0; n--)
      covered[from][n] = Math.max(
        covered[from][n + 1],
        covered[from + 1][n],
        taken(from, n),
      );
  const out = new Map<number, number>();
  for (let from = 0, n = 0; from < pieces.length && n < known.length; ) {
    if (taken(from, n) > 0 && taken(from, n) === covered[from][n]) {
      out.set(from, phrases[n].length);
      from += phrases[n].length;
      n += 1;
    } else if (covered[from][n + 1] === covered[from][n]) {
      n += 1;
    } else {
      from += 1;
    }
  }
  return out;
};

/** "a, b" into ["a", "b"]: trimmed, no blanks, no repeats ignoring case. The
 * comma of a number parts nothing, nor does one inside a phrase of `known`, the
 * ones the field was filled with. */
export const splitHeard = (text: string, known: string[] = []): string[] => {
  if (known.length > 0 && text === known.join(", ")) return [...known];
  const written = text.split(COMMA);
  const pieces = written.map(tidy);
  const kept = stillThere(pieces, known);
  const whole = known.map(atCommas).filter((parts) => parts.length > 1);
  const starts = (parts: string[], from: number, end: number) =>
    from + parts.length <= end &&
    parts.every((part, i) => same(part, pieces[from + i]));
  const out: string[] = [];
  for (let from = 0; from < pieces.length; ) {
    let length = kept.get(from);
    if (length === undefined) {
      let end = from + 1;
      while (end < pieces.length && !kept.has(end)) end++;
      // Moved or typed again: the longest phrase that is here.
      length = whole
        .filter((parts) => starts(parts, from, end))
        .reduce((most, parts) => Math.max(most, parts.length), 1);
    }
    const heard = tidy(written.slice(from, from + length).join(","));
    if (heard && !out.some((h) => same(h, heard))) out.push(heard);
    from += length;
  }
  return out;
};

/** Every word in either list once, A to Z ignoring case, with what it replaces. */
export const buildEntries = (
  { custom_words, word_aliases }: DictionaryLists,
  learned: LearnedEntry[] = [],
  context: { meta?: WordMeta[]; folders?: Folder[] } = {},
): DictionaryEntry[] => {
  const entries: DictionaryEntry[] = [];
  const find = (word: string) => entries.find((e) => same(e.word, word));
  for (const word of custom_words) {
    if (!find(word)) entries.push(blankEntry(word, [], null));
  }
  for (const alias of word_aliases) {
    const entry = find(alias.word);
    const heard = alias.heard ?? [];
    const target =
      entry ?? blankEntry(alias.word, [...heard], alias.replace ?? null);
    if (entry) {
      if (entry.replace === null && alias.replace)
        entry.replace = alias.replace;
      for (const h of heard) {
        if (!entry.heard.some((x) => same(x, h))) entry.heard.push(h);
      }
    } else {
      entries.push(target);
    }
    for (const w of alias.only_with ?? []) {
      const only = (target.onlyWith ??= []);
      if (!only.some((x) => same(x, w))) only.push(w);
    }
  }
  const lists = { custom_words, word_aliases };
  for (const item of learned) {
    // A pair for its own word, or for a phrase another entry catches, is
    // not a row: the second is asked about instead (learnedClashes).
    if (same(item.heard, item.meant)) continue;
    if (catchersOf(lists, item.heard, item.meant).length > 0) continue;
    let entry = find(item.meant);
    if (!entry) {
      entry = blankEntry(item.meant, [], null);
      entries.push(entry);
    }
    if (!entry.heard.some((x) => same(x, item.heard))) {
      entry.heard.push(item.heard);
    }
    const summary = entry.learned ?? {
      stage: item.stage,
      confirmed: 0,
      rejected: 0,
      mics: [],
      apps: [],
      pairs: [],
    };
    if (STAGE_RANK[item.stage] > STAGE_RANK[summary.stage]) {
      summary.stage = item.stage;
    }
    summary.confirmed += item.confirmed;
    summary.rejected += item.rejected;
    for (const mic of item.mics) {
      if (!summary.mics.some((m) => same(m, mic))) summary.mics.push(mic);
    }
    for (const app of item.apps) {
      if (!summary.apps.some((a) => same(a, app))) summary.apps.push(app);
    }
    summary.pairs.push({ heard: item.heard, meant: item.meant });
    entry.learned = summary;
  }
  const meta = context.meta ?? [];
  const folders = context.folders ?? [];
  for (const entry of entries) {
    const row = metaOf(meta, entry.word);
    entry.ownPriority = row?.priority ?? null;
    entry.priority = effectivePriority(entry.word, meta, folders);
    if (row?.origin) entry.origin = row.origin;
    if (row?.added_at != null) entry.addedAt = row.added_at;
  }
  return entries.sort((a, b) =>
    a.word.localeCompare(b.word, undefined, { sensitivity: "base" }),
  );
};

const isDigit = (c: string | undefined) => c !== undefined && /\p{N}/u.test(c);

const heardKey = (heard: string) =>
  heard
    .split(/[\s-]+/)
    .map((w) =>
      // Letter by letter, as the backend does: a whole word would lowercase a
      // final Greek sigma differently. A mark inside a number counts: "1,5" is
      // not "15", and "24/7" is not "247".
      [...w]
        .filter(
          (c, i, all) =>
            /[\p{Alphabetic}\p{N}]/u.test(c) ||
            (/[.,:/]/.test(c) && isDigit(all[i - 1]) && isDigit(all[i + 1])),
        )
        .map((c) => c.toLowerCase())
        .join(""),
    )
    .filter(Boolean)
    .join(" ");

/** The marks a "heard as" phrase needs after it to match: "++" for "C++". */
const heardMarks = (heard: string) =>
  /[\p{L}\p{N}]([+#]+)[^\p{L}\p{N}]*$/u.exec(heard)?.[1] ?? "";

/** Whether two "heard as" phrases catch the same words: a hyphen counts as a
 * space, and case and marks other than those of "C++" and "C#" don't count
 * (mirrors `same_heard` in src-tauri/src/audio_toolkit/text.rs). */
export const sameHeard = (a: string, b: string) => {
  const [left, right] = [heardKey(a), heardKey(b)];
  return left && right
    ? left === right && heardMarks(a) === heardMarks(b)
    : same(a.trim(), b.trim());
};

/** The learned pairs of the entries that lose `heard` to `word`: left in place,
 * each would ask the same question again. A third word learned for the phrase
 * was not asked about, so it stays. */
export const outvoted = (
  lists: DictionaryLists,
  learned: LearnedEntry[],
  heard: string,
  word: string,
): LearnedPair[] => {
  const losing = lists.word_aliases.filter((a) => catches(a, heard, word));
  return learned
    .filter(
      (l) =>
        sameHeard(l.heard, heard) && losing.some((a) => same(a.word, l.meant)),
    )
    .map(({ heard, meant }) => ({ heard, meant }));
};

/** Whether an entry other than `word` rewrites `heard`. */
const catches = (
  alias: DictionaryLists["word_aliases"][number],
  heard: string,
  word: string,
) =>
  !same(alias.word, word) &&
  (alias.heard ?? []).some((h) => sameHeard(h, heard));

/**
 * The entries other than `word` that already rewrite `heard`. A learned or
 * suggested word for that phrase would fight them, so the person is asked
 * which to keep.
 */
export const catchersOf = (
  lists: DictionaryLists,
  heard: string,
  word: string,
): string[] =>
  lists.word_aliases
    .filter((a) => catches(a, heard, word))
    .map((a) => a.word)
    .filter((w, i, all) => all.findIndex((x) => same(x, w)) === i);

/** The learned pairs of the entry `from` that are still a question once
 * `next` is saved, as questions for `word`, which takes its place. */
export const questionsFor = (
  next: DictionaryLists,
  learned: LearnedEntry[],
  from: string,
  word: string,
): { heard: string; word: string }[] =>
  learned
    .filter(
      (item) =>
        same(item.meant, from) &&
        catchersOf(next, item.heard, word).length > 0 &&
        !next.word_aliases.some(
          (a) =>
            same(a.word, word) &&
            (a.heard ?? []).some((h) => sameHeard(h, item.heard)),
        ),
    )
    .map(({ heard }) => ({ heard, word }));

/** A learned word for a phrase another entry already rewrites. */
export interface SwapClash {
  heard: string;
  word: string;
  /** The entries that rewrite the phrase now. */
  current: string[];
}

/** The learned pairs whose phrase another entry already rewrites. */
export const learnedClashes = (
  lists: DictionaryLists,
  learned: LearnedEntry[],
): SwapClash[] =>
  learned.flatMap((item) => {
    if (same(item.heard, item.meant)) return [];
    const current = catchersOf(lists, item.heard, item.meant);
    return current.length === 0
      ? []
      : [{ heard: item.heard, word: item.meant, current }];
  });

/** One row of what was learned, written as it is stored. */
type LearnedPair = { heard: string; meant: string };

/** A phrase that is asked about, and where the other word came from: the pairs
 * it was learned as, and whether it waits as a suggestion. */
export type OpenClash = SwapClash & {
  learned: LearnedPair[];
  suggested: boolean;
};

/** Every question to ask, once each: the same swap can be both learned and
 * waiting as a suggestion. */
export const openClashes = (
  lists: DictionaryLists,
  suggestions: { heard: string; word: string }[],
  learned: LearnedEntry[],
): OpenClash[] => {
  const suggested = suggestions.flatMap(({ heard, word }) => {
    const current = catchersOf(lists, heard, word);
    return current.length === 0
      ? []
      : [{ heard, word, current, learned: [], suggested: true }];
  });
  const all: OpenClash[] = [...suggested];
  for (const clash of learnedClashes(lists, learned)) {
    const twin = all.find(
      (c) => sameHeard(c.heard, clash.heard) && samePhrase(c.word, clash.word),
    );
    const pair = { heard: clash.heard, meant: clash.word };
    if (twin) twin.learned.push(pair);
    else all.push({ ...clash, learned: [pair], suggested: false });
  }
  return all;
};

const blankEntry = (
  word: string,
  heard: string[],
  replace: AliasReplace | null,
): DictionaryEntry => ({
  word,
  heard,
  replace,
  priority: "medium",
  ownPriority: null,
});

/** The record kept for a word, ignoring case. */
export const metaOf = (meta: WordMeta[], word: string): WordMeta | undefined =>
  meta.find((m) => same(m.word, word));

/** A word's own priority, else its folder's default, else Medium. */
export const effectivePriority = (
  word: string,
  meta: WordMeta[],
  folders: Folder[],
): WordPriority => {
  const own = metaOf(meta, word)?.priority;
  if (own) return own;
  const home = folders.find((f) => f.words.some((w) => same(w, word)));
  return home?.priority ?? "medium";
};

const tidyMeta = (meta: WordMeta[]): WordMeta[] =>
  meta.filter((m) => m.priority || m.origin);

/** Sets (or, with null, clears) the own priority of the named words. */
export const setPriorityFor = (
  meta: WordMeta[],
  words: string[],
  priority: WordPriority | null,
): WordMeta[] => {
  let next = [...meta];
  for (const word of words) {
    const at = next.findIndex((m) => same(m.word, word));
    if (at === -1) {
      if (priority) next.push({ word, priority, origin: null, added_at: null });
    } else {
      next[at] = { ...next[at], priority };
    }
  }
  next = tidyMeta(next);
  return next;
};

/** Notes where an entry came from, unless that is already recorded. */
export const noteOrigin = (
  meta: WordMeta[],
  word: string,
  origin: WordOrigin,
  now: number,
): WordMeta[] => {
  const at = meta.findIndex((m) => same(m.word, word));
  if (at === -1) {
    return [...meta, { word, priority: null, origin, added_at: now }];
  }
  if (meta[at].origin) return meta;
  const next = [...meta];
  next[at] = { ...next[at], origin, added_at: now };
  return next;
};

/** A renamed word keeps its record; any record already under `to` is replaced. */
export const renameMeta = (
  meta: WordMeta[],
  from: string,
  to: string,
): WordMeta[] => {
  if (same(from, to)) {
    return meta.map((m) => (same(m.word, from) ? { ...m, word: to } : m));
  }
  const moved = metaOf(meta, from);
  const rest = meta.filter((m) => !same(m.word, from) && !same(m.word, to));
  return moved ? [...rest, { ...moved, word: to }] : rest;
};

/** Drops the records of deleted words. */
export const removeMeta = (meta: WordMeta[], words: string[]): WordMeta[] =>
  meta.filter((m) => !words.some((w) => same(w, m.word)));

/** The entries sorted by priority, keeping their order within a priority. */
export const sortByPriority = (
  entries: DictionaryEntry[],
  low: boolean,
): DictionaryEntry[] =>
  [...entries].sort((a, b) =>
    low
      ? priorityRank(b.priority) - priorityRank(a.priority)
      : priorityRank(a.priority) - priorityRank(b.priority),
  );

/** Adds a word to custom_words, and merges `heard` into its alias if given. */
export const addWord = (
  lists: DictionaryLists,
  word: string,
  heard: string[],
): DictionaryLists => {
  const existing = lists.custom_words.find((w) => same(w, word));
  const custom_words = existing
    ? lists.custom_words
    : [...lists.custom_words, word];
  if (heard.length === 0)
    return { custom_words, word_aliases: lists.word_aliases };

  const target = existing ?? word;
  const at = lists.word_aliases.findIndex((a) => same(a.word, target));
  if (at === -1) {
    return {
      custom_words,
      word_aliases: [...lists.word_aliases, { word: target, heard }],
    };
  }
  const merged = [...(lists.word_aliases[at].heard ?? [])];
  for (const h of heard) if (!merged.some((m) => same(m, h))) merged.push(h);
  const word_aliases = [...lists.word_aliases];
  word_aliases[at] = { ...word_aliases[at], heard: merged };
  return { custom_words, word_aliases };
};

/** Removes a word from both lists. */
export const removeWord = (
  lists: DictionaryLists,
  word: string,
): DictionaryLists => ({
  custom_words: lists.custom_words.filter((w) => !same(w, word)),
  word_aliases: lists.word_aliases.filter((a) => !same(a.word, word)),
});

/** Renames `from` to `to` in both lists and sets its misheard phrases. */
export const editWord = (
  lists: DictionaryLists,
  from: string,
  to: string,
  heard: string[],
  replace: AliasReplace | null,
  onlyWith: string[] = [],
): DictionaryLists => {
  const cleared = removeWord(lists, from);
  const others = same(from, to) ? cleared : removeWord(cleared, to);
  const added = addWord(others, to, heard);
  if (heard.length === 0 || (replace === null && onlyWith.length === 0)) {
    return added;
  }
  return {
    custom_words: added.custom_words,
    word_aliases: added.word_aliases.map((a) =>
      same(a.word, to)
        ? {
            ...a,
            ...(replace === null ? {} : { replace }),
            ...(onlyWith.length > 0 ? { only_with: onlyWith } : {}),
          }
        : a,
    ),
  };
};

/**
 * Sets the replace mode on the alias of every named word that has heard
 * phrases. The learned phrases in `shown` join the alias first, so the mode
 * goes for every phrase the row shows. Words without phrases (and unknown
 * words) are left as they are.
 */
export const setReplaceFor = (
  lists: DictionaryLists,
  words: string[],
  replace: AliasReplace,
  shown: DictionaryEntry[] = [],
): DictionaryLists => {
  const named = (word: string) => words.some((w) => same(w, word));
  const next = shown
    .filter((e) => named(e.word) && e.heard.length > 0)
    .reduce((all, e) => {
      // A phrase another word already takes stays a question for the page to
      // ask: two saved rules for it would leave one of them dead.
      const free = e.heard.filter(
        (h) => catchersOf(all, h, e.word).length === 0,
      );
      return free.length > 0 ? addWord(all, e.word, free) : all;
    }, lists);
  return {
    custom_words: next.custom_words,
    word_aliases: next.word_aliases.map((a) =>
      named(a.word) && (a.heard ?? []).length > 0 ? { ...a, replace } : a,
    ),
  };
};

/** Removes every named word from both lists. */
export const removeWords = (
  lists: DictionaryLists,
  words: string[],
): DictionaryLists => words.reduce(removeWord, lists);

/** A folder with every field present. Folders only group the list visually. */
export interface Folder {
  name: string;
  words: string[];
  collapsed: boolean;
  /** The priority of its words that have none of their own. */
  priority?: WordPriority | null;
  /** A flat emoji shown in place of the folder glyph. */
  icon?: string | null;
}

/** Fills in the fields an older or partial store may lack. */
export const normalizeFolders = (
  folders: DictionaryFolder[] | null | undefined,
): Folder[] =>
  (folders ?? []).map((f) => ({
    name: f.name,
    words: f.words ?? [],
    collapsed: f.collapsed ?? false,
    ...(f.priority ? { priority: f.priority } : {}),
    ...(f.icon ? { icon: f.icon } : {}),
  }));

/** Sets (or, with null, clears) a folder's icon. */
export const setFolderIcon = (
  folders: Folder[],
  name: string,
  icon: string | null,
): Folder[] =>
  folders.map((f) => {
    if (!sameName(f.name, name)) return f;
    const { icon: _old, ...rest } = f;
    return icon ? { ...rest, icon } : rest;
  });

/** Sets (or, with null, clears) a folder's default priority. */
export const setFolderPriority = (
  folders: Folder[],
  name: string,
  priority: WordPriority | null,
): Folder[] =>
  folders.map((f) => {
    if (!sameName(f.name, name)) return f;
    const { priority: _old, ...rest } = f;
    return priority ? { ...rest, priority } : rest;
  });

const sameName = (a: string, b: string) =>
  a.trim().toLowerCase() === b.trim().toLowerCase();

/** The name of the folder holding `word`, or null when it is unfiled. */
export const folderOf = (folders: Folder[], word: string): string | null =>
  folders.find((f) => f.words.some((w) => same(w, word)))?.name ?? null;

/** "New Folder", then "New Folder 2", and so on: the first name not taken. */
export const uniqueFolderName = (folders: Folder[], base: string): string => {
  let name = base;
  for (let n = 2; folders.some((f) => sameName(f.name, name)); n++) {
    name = `${base} ${n}`;
  }
  return name;
};

/** Adds an empty folder; a taken name gets a number. */
export const createFolder = (folders: Folder[], name: string): Folder[] => [
  ...folders,
  { name: uniqueFolderName(folders, name.trim()), words: [], collapsed: false },
];

/**
 * Renames a folder. An empty name or one another folder has (ignoring case)
 * changes nothing.
 */
export const renameFolder = (
  folders: Folder[],
  from: string,
  to: string,
): Folder[] => {
  const name = to.trim();
  if (!name) return folders;
  if (folders.some((f) => !sameName(f.name, from) && sameName(f.name, name)))
    return folders;
  return folders.map((f) => (sameName(f.name, from) ? { ...f, name } : f));
};

/** Removes a folder; its words become unfiled. */
export const deleteFolder = (folders: Folder[], name: string): Folder[] =>
  folders.filter((f) => !sameName(f.name, name));

export const setFolderCollapsed = (
  folders: Folder[],
  name: string,
  collapsed: boolean,
): Folder[] =>
  folders.map((f) => (sameName(f.name, name) ? { ...f, collapsed } : f));

/** Collapses or expands every folder at once. */
export const setAllFoldersCollapsed = (
  folders: Folder[],
  collapsed: boolean,
): Folder[] => folders.map((f) => ({ ...f, collapsed }));

/**
 * Moves words into a folder, out of whichever one held them. A target of
 * null (or an unknown folder) takes them out of every folder.
 */
export const moveWordsToFolder = (
  folders: Folder[],
  words: string[],
  target: string | null,
): Folder[] =>
  folders.map((f) => {
    const kept = f.words.filter((w) => !words.some((x) => same(x, w)));
    if (target === null || !sameName(f.name, target)) {
      return kept.length === f.words.length ? f : { ...f, words: kept };
    }
    const added = words.filter(
      (w, i) => words.findIndex((x) => same(x, w)) === i,
    );
    return { ...f, words: [...kept, ...added] };
  });

/** Drops deleted words from every folder. */
export const removeWordsFromFolders = (
  folders: Folder[],
  words: string[],
): Folder[] => moveWordsToFolder(folders, words, null);

/** A renamed word keeps its folder; any other folder holding `to` loses it. */
export const renameWordInFolders = (
  folders: Folder[],
  from: string,
  to: string,
): Folder[] => {
  const home = folderOf(folders, from);
  if (home === null || same(from, to)) {
    return same(from, to) || home === null
      ? folders
      : moveWordsToFolder(folders, [to], null);
  }
  return moveWordsToFolder(
    moveWordsToFolder(folders, [to], null),
    [from],
    null,
  ).map((f) =>
    sameName(f.name, home) ? { ...f, words: [...f.words, to] } : f,
  );
};

export interface FolderGroup {
  folder: Folder;
  /** The folder's words that are listed (all of them, or the filter's matches). */
  entries: DictionaryEntry[];
  /** Closed folders hide their words, except while filtering. */
  expanded: boolean;
}

/**
 * Folders first (A to Z), each with its listed words, then the unfiled words.
 * While filtering, folders with no match are left out and the rest are open.
 */
export const groupEntries = (
  shown: DictionaryEntry[],
  folders: Folder[],
  filtering: boolean,
): { groups: FolderGroup[]; unfiled: DictionaryEntry[] } => {
  const byFolder = new Map<string, DictionaryEntry[]>();
  const unfiled: DictionaryEntry[] = [];
  for (const entry of shown) {
    const home = folderOf(folders, entry.word);
    if (home === null) unfiled.push(entry);
    else byFolder.set(home, [...(byFolder.get(home) ?? []), entry]);
  }
  const groups = [...folders]
    .sort((a, b) =>
      a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
    )
    .map((folder) => ({
      folder,
      entries: byFolder.get(folder.name) ?? [],
      expanded: filtering || !folder.collapsed,
    }))
    .filter((g) => !filtering || g.entries.length > 0);
  return { groups, unfiled };
};

/** A phrase compared whole, ignoring case and the space around and inside it. */
export const phraseKey = (text: string) =>
  text.trim().replace(/\s+/g, " ").toLowerCase();

/** A word with case, spaces and hyphens taken out: "Sun Dial" is "sun-dial". */
export const wordKey = (word: string) =>
  word.replace(/[\s-]+/g, "").toLowerCase();

const samePhrase = (a: string, b: string) => phraseKey(a) === phraseKey(b);

export type ConflictKind = "heard" | "same";

/**
 * Two entries that fight. `heard`: a phrase `entry` is heard as is the word of
 * `other`, so each rewrites the other's output. `same`: the two words differ
 * only in case, spaces or hyphens.
 */
export interface Conflict {
  kind: ConflictKind;
  entry: string;
  other: string;
  /** The clashing phrase, for `heard`. */
  heard?: string;
}

/** Every entry word once, custom words first. */
const entryWords = ({ custom_words, word_aliases }: DictionaryLists) => {
  const words: string[] = [];
  for (const raw of [...custom_words, ...word_aliases.map((a) => a.word)]) {
    const word = raw.trim();
    if (word && !words.some((w) => samePhrase(w, word))) words.push(word);
  }
  return words;
};

/** Every conflict in the lists, each once. */
export const findConflicts = (lists: DictionaryLists): Conflict[] => {
  const words = entryWords(lists);
  const found: Conflict[] = [];
  for (const alias of lists.word_aliases) {
    for (const heard of alias.heard ?? []) {
      for (const word of words) {
        if (samePhrase(word, alias.word) || !samePhrase(word, heard)) continue;
        const clash: Conflict = {
          kind: "heard",
          entry: alias.word.trim(),
          other: word,
          heard: heard.trim(),
        };
        if (!found.some((c) => sameConflict(c, clash))) found.push(clash);
      }
    }
  }
  words.forEach((a, i) => {
    for (const b of words.slice(i + 1)) {
      if (wordKey(a) !== "" && wordKey(a) === wordKey(b)) {
        found.push({ kind: "same", entry: a, other: b });
      }
    }
  });
  return found;
};

const sameConflict = (a: Conflict, b: Conflict) =>
  a.kind === b.kind &&
  samePhrase(a.entry, b.entry) &&
  samePhrase(a.other, b.other) &&
  samePhrase(a.heard ?? "", b.heard ?? "");

/** One clash between two entries, however many ways they clash. */
export interface ConflictPair {
  /** The entry the person is looking at first: the one holding the phrase. */
  first: string;
  second: string;
  conflicts: Conflict[];
}

/** The conflicts grouped by the two entries involved. */
export const conflictPairs = (conflicts: Conflict[]): ConflictPair[] => {
  const pairs: ConflictPair[] = [];
  for (const c of conflicts) {
    const found = pairs.find(
      (p) =>
        (samePhrase(p.first, c.entry) && samePhrase(p.second, c.other)) ||
        (samePhrase(p.first, c.other) && samePhrase(p.second, c.entry)),
    );
    if (found) found.conflicts.push(c);
    else pairs.push({ first: c.entry, second: c.other, conflicts: [c] });
  }
  return pairs;
};

/** The conflicts that involve `word`. */
export const conflictsOf = (conflicts: Conflict[], word: string) =>
  conflicts.filter(
    (c) => samePhrase(c.entry, word) || samePhrase(c.other, word),
  );

/** How a proposed entry clashes with one that is already there. */
export interface ProposedConflict {
  /** `replaced`: the other entry already hears this word as something else's
   * phrase. `isWord`: one of this entry's phrases is the other's word.
   * `same`: the words differ only in case, spaces or hyphens.
   * `exists`: an entry was renamed to a word that has its own entry. */
  kind: "replaced" | "isWord" | "same" | "exists";
  /** The existing entry it clashes with. */
  other: string;
}

/**
 * The first clash between a proposed entry (`word`, heard as `heard`) and the
 * entries in `lists`, which must not include the entry being edited.
 */
export const proposedConflict = (
  lists: DictionaryLists,
  word: string,
  heard: string[],
): ProposedConflict | null => {
  const entries = buildEntries(lists);
  const others = entries.filter((e) => !samePhrase(e.word, word));
  for (const e of others) {
    if (e.heard.some((h) => samePhrase(h, word))) {
      return { kind: "replaced", other: e.word };
    }
  }
  for (const e of others) {
    if (heard.some((h) => samePhrase(h, e.word))) {
      return { kind: "isWord", other: e.word };
    }
  }
  for (const e of others) {
    if (wordKey(e.word) !== "" && wordKey(e.word) === wordKey(word)) {
      return { kind: "same", other: e.word };
    }
  }
  return null;
};

/** The phrases of an entry that are replaced only when the speech model doubted
 * them, because nobody chose a rule: the everyday ones, unless the entry is
 * High. Mirrors the backend's `effective_dictionary` and `replace_for`. */
export const unsurePhrases = (
  entry: Pick<DictionaryEntry, "replace" | "priority" | "heard">,
  everyday: Set<string>,
): string[] =>
  entry.replace === null && entry.priority !== "high"
    ? entry.heard.filter((h) => everyday.has(h.toLowerCase()))
    : [];

/**
 * The rule in force for an entry: the one it chose, else When Unsure when that
 * goes for every phrase (see `unsurePhrases`), else Always.
 */
export const replaceMode = (
  entry: Pick<DictionaryEntry, "replace" | "priority" | "heard">,
  everyday: Set<string>,
): AliasReplace =>
  entry.replace ??
  (entry.heard.length > 0 &&
  unsurePhrases(entry, everyday).length === entry.heard.length
    ? "when_unsure"
    : "always");

/** The words and phrases an entry carries into `target`: they become phrases of
 * it, except any that is itself an entry's word. */
const carriedPhrases = (
  lists: DictionaryLists,
  target: string,
  word: string,
  heard: string[],
): string[] => {
  const words = entryWords(lists);
  const already =
    buildEntries(lists).find((e) => samePhrase(e.word, target))?.heard ?? [];
  return [word, ...heard].filter(
    (h, i, all) =>
      h.trim() !== "" &&
      !samePhrase(h, target) &&
      !words.some((w) => samePhrase(w, h)) &&
      !already.some((a) => samePhrase(a, h)) &&
      all.findIndex((x) => samePhrase(x, h)) === i,
  );
};

/** The first clash an edit of `from` into `word` would make. A new word that is
 * already there just gains the phrases, but a rename to it would lose one of
 * the two entries, so it clashes. Listed words that are only learned count. */
export const editConflict = (
  lists: DictionaryLists,
  from: string,
  word: string,
  heard: string[],
  learned: LearnedEntry[] = [],
): ProposedConflict | null => {
  const others = removeWord(lists, from);
  const twin =
    buildEntries(others).find((e) => samePhrase(e.word, word)) ??
    buildEntries(lists, learned).find(
      (e) => !same(e.word, from) && samePhrase(e.word, word),
    );
  return twin
    ? { kind: "exists", other: twin.word }
    : proposedConflict(others, word, heard);
};

/** The fields of the entry editor. */
export interface EntryFields {
  word: string;
  heard: string[];
  replace: AliasReplace;
  onlyWith: string[];
}

/** What to save for an editor opened on `opened` and now holding `typed`: only
 * what the user changed, applied to the entry as it is `now`. The mode is the
 * one shown, which follows the entry until it is chosen. */
export const rebaseEdit = (
  opened: EntryFields,
  now: EntryFields,
  typed: EntryFields,
): EntryFields => {
  const list = (from: string[], current: string[], to: string[]) => {
    const has = (all: string[], word: string) => all.some((x) => same(x, word));
    return [
      ...to.filter((w) => !has(from, w) || has(current, w)),
      ...current.filter((w) => !has(from, w) && !has(to, w)),
    ];
  };
  return {
    word: typed.word === opened.word ? now.word : typed.word,
    heard: list(opened.heard, now.heard, typed.heard),
    replace: typed.replace,
    onlyWith: list(opened.onlyWith, now.onlyWith, typed.onlyWith),
  };
};

/** The mode to save with `next`: none for an `entry` that has none, whose
 * context words and shown mode (`shown`) are the same as before, with no mode
 * `picked` in the menu. Other phrases don't choose one: each has its own rule. */
export const modeToSave = (
  entry: Pick<DictionaryEntry, "replace" | "onlyWith"> | undefined,
  shown: AliasReplace | undefined,
  next: EntryFields,
  picked: boolean,
): AliasReplace | null => {
  const equal = (a: string[], b: string[]) =>
    a.length === b.length && a.every((w) => b.some((x) => same(x, w)));
  const untouched =
    !picked &&
    entry?.replace === null &&
    next.replace === shown &&
    equal(next.onlyWith, entry.onlyWith ?? []);
  return untouched ? null : next.replace;
};

/** The phrases learned for `entry` since its row was drawn: a rename or a merge
 * takes them along. */
export const learnedSince = (
  lists: DictionaryLists,
  entry: DictionaryEntry | undefined,
  learned: LearnedEntry[],
): string[] =>
  entry
    ? (buildEntries(lists, learned)
        .find((e) => same(e.word, entry.word))
        ?.heard.filter((h) => !entry.heard.some((x) => same(x, h))) ?? [])
    : [];

/** The learned pairs that would bring back what an edit of `entry` took away:
 * all of them after a rename, else those whose phrase was removed. */
export const staleLearnedPairs = (
  entry: DictionaryEntry,
  learned: LearnedEntry[],
  word: string,
  heard: string[],
): { heard: string; meant: string }[] =>
  learned
    .filter(
      (item) =>
        same(item.meant, entry.word) &&
        (!same(entry.word, word) ||
          (entry.heard.some((h) => same(h, item.heard)) &&
            !heard.some((h) => same(h, item.heard)))),
    )
    .map(({ heard, meant }) => ({ heard, meant }));

/** Whether merging would add anything to the target's heard list. */
export const mergeAdds = (
  lists: DictionaryLists,
  target: string,
  word: string,
  heard: string[],
): boolean => carriedPhrases(lists, target, word, heard).length > 0;

export const mergeInto = (
  lists: DictionaryLists,
  target: string,
  word: string,
  heard: string[],
): DictionaryLists => {
  const carried = carriedPhrases(lists, target, word, heard);
  return carried.length === 0 ? lists : addWord(lists, target, carried);
};

/**
 * Settles one conflict by keeping one entry. The other is removed and what it
 * carried, learned phrases too, becomes phrases of the one kept. `keep` names
 * the entry kept: "first" is `pair.first`, "second" the other.
 */
export const resolveConflict = (
  lists: DictionaryLists,
  pair: ConflictPair,
  keep: "first" | "second",
  learned: LearnedEntry[] = [],
): DictionaryLists => {
  const kept = keep === "first" ? pair.first : pair.second;
  const gone = keep === "first" ? pair.second : pair.first;
  const goneEntry = buildEntries(lists, learned).find((e) =>
    samePhrase(e.word, gone),
  );
  const without = removeWord(lists, gone);
  return mergeInto(without, kept, gone, goneEntry?.heard ?? []);
};
