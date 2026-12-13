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

/** Trims, drops characters that break matching, and folds runs of spaces. */
export const normalizeWord = (word: string) =>
  word
    .replace(/[<>"']/g, "")
    .replace(/\s+/g, " ")
    .trim();

/** "a, b" into ["a", "b"]: trimmed, no blanks, no repeats ignoring case. */
export const splitHeard = (text: string): string[] => {
  const out: string[] = [];
  for (const piece of text.split(",")) {
    const heard = piece.replace(/\s+/g, " ").trim();
    if (heard && !out.some((h) => same(h, heard))) out.push(heard);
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
    if (catcherOf(lists, item.heard, item.meant) !== null) continue;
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

/**
 * The entry other than `word` that already rewrites `heard`, or null. A
 * learned or suggested word for that phrase would fight it, so the person
 * is asked which to keep.
 */
export const catcherOf = (
  lists: DictionaryLists,
  heard: string,
  word: string,
): string | null =>
  lists.word_aliases.find(
    (a) => !same(a.word, word) && (a.heard ?? []).some((h) => same(h, heard)),
  )?.word ?? null;

/** A learned word for a phrase another entry already rewrites. */
export interface SwapClash {
  heard: string;
  word: string;
  /** The entry that rewrites the phrase now. */
  current: string;
}

/** The learned pairs whose phrase another entry already rewrites. */
export const learnedClashes = (
  lists: DictionaryLists,
  learned: LearnedEntry[],
): SwapClash[] =>
  learned.flatMap((item) => {
    if (same(item.heard, item.meant)) return [];
    const current = catcherOf(lists, item.heard, item.meant);
    return current === null
      ? []
      : [{ heard: item.heard, word: item.meant, current }];
  });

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
 * phrases. Words without phrases (and unknown words) are left as they are.
 */
export const setReplaceFor = (
  lists: DictionaryLists,
  words: string[],
  replace: AliasReplace,
): DictionaryLists => ({
  custom_words: lists.custom_words,
  word_aliases: lists.word_aliases.map((a) =>
    words.some((w) => same(w, a.word)) && (a.heard ?? []).length > 0
      ? { ...a, replace }
      : a,
  ),
});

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
   * `same`: the words differ only in case, spaces or hyphens. */
  kind: "replaced" | "isWord" | "same";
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

/**
 * Folds an entry into `target`: the words and phrases it carried become
 * phrases of `target`, except any that is itself an entry's word.
 */
/**
 * The rule in force for an entry: the one it chose, else Always for a High
 * entry (its own priority or its folder's), else When Unsure when every phrase
 * is an everyday phrase. Mirrors the backend's `effective_dictionary`.
 */
export const replaceMode = (
  entry: Pick<DictionaryEntry, "replace" | "priority" | "heard">,
  everyday: Set<string>,
): AliasReplace =>
  entry.replace ??
  (entry.priority !== "high" &&
  entry.heard.length > 0 &&
  entry.heard.every((h) => everyday.has(h.toLowerCase()))
    ? "when_unsure"
    : "always");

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
      !words.some((w) => samePhrase(w, h)) &&
      !already.some((a) => samePhrase(a, h)) &&
      all.findIndex((x) => samePhrase(x, h)) === i,
  );
};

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
 * carried becomes phrases of the one kept. `keep` names the entry kept:
 * "first" is `pair.first`, "second" the other.
 */
export const resolveConflict = (
  lists: DictionaryLists,
  pair: ConflictPair,
  keep: "first" | "second",
): DictionaryLists => {
  const kept = keep === "first" ? pair.first : pair.second;
  const gone = keep === "first" ? pair.second : pair.first;
  const goneEntry = buildEntries(lists).find((e) => samePhrase(e.word, gone));
  const without = removeWord(lists, gone);
  return mergeInto(without, kept, gone, goneEntry?.heard ?? []);
};
