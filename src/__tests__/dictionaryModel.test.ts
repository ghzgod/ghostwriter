import { describe, expect, test } from "bun:test";
import {
  addWord,
  buildEntries,
  learnedClashes,
  conflictPairs,
  conflictsOf,
  effectivePriority,
  findConflicts,
  mergeAdds,
  replaceMode,
  unsurePhrases,
  mergeInto,
  noteOrigin,
  normalizeFolders,
  proposedConflict,
  removeMeta,
  renameMeta,
  resolveConflict,
  setFolderPriority,
  setPriorityFor,
  sortByPriority,
  createFolder,
  deleteFolder,
  editConflict,
  editWord,
  folderOf,
  groupEntries,
  moveWordsToFolder,
  removeWordsFromFolders,
  renameFolder,
  renameWordInFolders,
  setAllFoldersCollapsed,
  setFolderCollapsed,
  setFolderIcon,
  uniqueFolderName,
  removeWord,
  removeWords,
  learnedSince,
  setReplaceFor,
  modeToSave,
  splitHeard,
  staleLearnedPairs,
  catchersOf,
  questionsFor,
  sameHeard,
  openClashes,
  outvoted,
  normalizeWord,
} from "../components/settings/dictionary/dictionaryModel";

const empty = { custom_words: [], word_aliases: [] };

describe("dictionaryModel", () => {
  test("a word keeps an apostrophe inside it and loses outer quotes", () => {
    for (const [typed, word] of [
      ["can't", "can't"],
      ["O'Dell", "O'Dell"],
      [" 'draft' ", "draft"],
      ['"new  file"', "new file"],
      ["<b>", "b"],
    ])
      expect(normalizeWord(typed)).toBe(word);
  });

  test("splitHeard trims and dedupes ignoring case", () => {
    expect(splitHeard(" cooper netties, Cooper Netties,, shiv on ")).toEqual([
      "cooper netties",
      "shiv on",
    ]);
  });

  test("a comma inside a number or a known phrase parts nothing", () => {
    expect(splitHeard("1,000, a thousand,2, b")).toEqual([
      "1,000",
      "a thousand",
      "2",
      "b",
    ]);
    const known = ["Zorp, Inc.", "zorp"];
    expect(splitHeard("Zorp, Inc., zorp, new one", known)).toEqual([
      "Zorp, Inc.",
      "zorp",
      "new one",
    ]);
    expect(splitHeard(known.join(", "), known)).toEqual(known);
    expect(splitHeard("Zorp, Inc.")).toEqual(["Zorp", "Inc."]);
    expect(splitHeard("१,०००, ١,٥")).toEqual(["१,०००", "١,٥"]);
  });

  test("phrases that read like others stay the ones they were", () => {
    const known = ["ready", "set", "ready, set"];
    expect(splitHeard(known.join(", "), known)).toEqual(known);
    expect(splitHeard("ready, set, ready, set, go", known)).toEqual([
      ...known,
      "go",
    ]);
    expect(splitHeard("set, ready, set", known)).toEqual(["set", "ready, set"]);
    // Removed, moved, and written in another way.
    expect(splitHeard("Zorp, Inc.", ["zorp", "Zorp, Inc."])).toEqual([
      "Zorp, Inc.",
    ]);
    expect(
      splitHeard("Foo, Ltd., Zorp, Inc.", ["Zorp, Inc.", "Foo, Ltd."]),
    ).toEqual(["Foo, Ltd.", "Zorp, Inc."]);
    expect(splitHeard("Zorp,Inc., new", ["Zorp,Inc."])).toEqual([
      "Zorp,Inc.",
      "new",
    ]);
  });

  test("an entry without a mode keeps none until something changes", () => {
    const entry = { replace: null };
    const next = {
      word: "Zorp",
      heard: ["zorp"],
      replace: "always" as const,
      onlyWith: [],
    };
    expect(modeToSave(entry, "always", next, false)).toBeNull();
    // Picked in the menu, even the one it showed.
    expect(modeToSave(entry, "always", next, true)).toBe("always");
    expect(modeToSave(entry, "when_unsure", next, false)).toBe("always");
    // Each phrase has a rule of its own, so other phrases choose none.
    expect(
      modeToSave(entry, "always", { ...next, heard: ["zorp", "zerp"] }, false),
    ).toBeNull();
    expect(
      modeToSave(entry, "always", { ...next, onlyWith: ["app"] }, false),
    ).toBe("always");
    expect(
      modeToSave({ ...entry, replace: "always" }, "always", next, false),
    ).toBe("always");
    expect(modeToSave(undefined, undefined, next, false)).toBe("always");
  });

  test("a word with misheard text lands in both lists and merges", () => {
    let lists = addWord(empty, "Kubernetes", ["cooper netties"]);
    lists = addWord(lists, "kubernetes", ["Cooper Netties", "cuber nettys"]);
    expect(lists.custom_words).toEqual(["Kubernetes"]);
    expect(lists.word_aliases).toEqual([
      { word: "Kubernetes", heard: ["cooper netties", "cuber nettys"] },
    ]);
  });

  test("entries are the union, sorted ignoring case", () => {
    const entries = buildEntries({
      custom_words: ["tower", "Tauri"],
      word_aliases: [{ word: "Siobhan", heard: ["shiv on"] }],
    });
    expect(entries.map((e) => e.word)).toEqual(["Siobhan", "Tauri", "tower"]);
  });

  test("edit renames in both lists, delete clears both", () => {
    const lists = addWord(empty, "Siobhan", ["shiv on"]);
    const edited = editWord(lists, "Siobhan", "Shivon", ["shiv on"], null);
    expect(edited.custom_words).toEqual(["Shivon"]);
    expect(edited.word_aliases).toEqual([
      { word: "Shivon", heard: ["shiv on"] },
    ]);
    expect(removeWord(edited, "Shivon")).toEqual(empty);
  });

  test("edit stores the chosen replace mode on the alias", () => {
    const lists = addWord(empty, "Kubernetes", ["cooper netties"]);
    const edited = editWord(
      lists,
      "Kubernetes",
      "Kubernetes",
      ["cooper netties"],
      "when_unsure",
    );
    expect(edited.word_aliases).toEqual([
      { word: "Kubernetes", heard: ["cooper netties"], replace: "when_unsure" },
    ]);
    expect(buildEntries(edited)[0].replace).toBe("when_unsure");
  });

  test("setReplaceFor changes only selected words that have phrases", () => {
    let lists = addWord(empty, "Kubernetes", ["cooper netties"]);
    lists = addWord(lists, "Siobhan", ["shiv on"]);
    lists = addWord(lists, "Plain", []);
    const next = setReplaceFor(lists, ["kubernetes", "Plain"], "when_unsure");
    expect(next.custom_words).toBe(lists.custom_words);
    expect(next.word_aliases).toEqual([
      { word: "Kubernetes", heard: ["cooper netties"], replace: "when_unsure" },
      { word: "Siobhan", heard: ["shiv on"] },
    ]);
  });

  test("setReplaceFor gives a word with only learned phrases its rule", () => {
    const lists = { custom_words: ["Kestrel"], word_aliases: [] };
    const shown = buildEntries(lists, [
      {
        heard: "castrol",
        meant: "Kestrel",
        stage: "auto",
        confirmed: 5,
        rejected: 0,
        mics: [],
        apps: [],
      } as never,
    ]);
    expect(
      setReplaceFor(lists, ["Kestrel"], "always", shown).word_aliases,
    ).toEqual([{ word: "Kestrel", heard: ["castrol"], replace: "always" }]);
  });

  test("setReplaceFor saves a phrase learned for two words only once", () => {
    const lists = { custom_words: ["Kestrel", "Castro"], word_aliases: [] };
    const learnedAs = (meant: string) =>
      ({
        heard: "castrol",
        meant,
        stage: "learning",
        confirmed: 1,
        rejected: 0,
        mics: [],
        apps: [],
      }) as never;
    const learned = [learnedAs("Kestrel"), learnedAs("Castro")];
    const next = setReplaceFor(
      lists,
      ["Kestrel", "Castro"],
      "always",
      buildEntries(lists, learned),
    );
    expect(next.word_aliases).toEqual([
      { word: "Castro", heard: ["castrol"], replace: "always" },
    ]);
    // The other word is a question on the page, not a second rule.
    expect(openClashes(next, [], learned)).toMatchObject([
      { heard: "castrol", word: "Kestrel", current: ["Castro"] },
    ]);
  });

  test("a phrase another word takes is a question however it is written", () => {
    const lists = {
      custom_words: [],
      word_aliases: [{ word: "Castro", heard: ["cast-rol"] }],
    };
    expect(catchersOf(lists, "Cast rol", "Kestrel")).toEqual(["Castro"]);
    expect(catchersOf(lists, "castrol", "Kestrel")).toEqual([]);
    expect(catchersOf(lists, "cast rol", "castro")).toEqual([]);
  });

  test("outvoted names only the learned pairs of the word that loses the phrase", () => {
    const pair = (heard: string, meant: string) => ({ heard, meant }) as never;
    expect(
      outvoted(
        {
          custom_words: [],
          word_aliases: [
            { word: "Castro", heard: ["cast-rol"] },
            { word: "Zibbo", heard: ["zip oh"] },
          ],
        },
        [
          pair("cast rol", "Castro"),
          pair("Cast-rol", "Kestrel"),
          pair("cast rol", "Castor"),
          pair("zip oh", "Zibbo"),
        ],
        "cast rol",
        "Kestrel",
      ),
    ).toEqual([{ heard: "cast rol", meant: "Castro" }]);
  });

  test("a question keeps the learned pairs as they are stored", () => {
    const pair = (heard: string, meant: string) => ({ heard, meant }) as never;
    const lists = {
      custom_words: [],
      word_aliases: [{ word: "Castro", heard: ["cast rol"] }],
    };
    expect(
      openClashes(
        lists,
        [{ heard: "cast rol", word: "Kestrel" }],
        [pair("cast-rol", "Kestrel"), pair("Cast rol", "kestrel")],
      ),
    ).toEqual([
      {
        heard: "cast rol",
        word: "Kestrel",
        current: ["Castro"],
        suggested: true,
        learned: [
          { heard: "cast-rol", meant: "Kestrel" },
          { heard: "Cast rol", meant: "kestrel" },
        ],
      },
    ]);
  });

  test("an unanswered question goes along with a new name", () => {
    const pair = (heard: string, meant: string) => ({ heard, meant }) as never;
    const learned = [
      pair("castrol", "Kestrel"),
      pair("kes trell", "Kestrel"),
      pair("castrol", "Zibbo"),
    ];
    const next = {
      custom_words: ["Kestrelle"],
      word_aliases: [{ word: "Castro", heard: ["castrol"] }],
    };
    expect(questionsFor(next, learned, "Kestrel", "Kestrelle")).toEqual([
      { heard: "castrol", word: "Kestrelle" },
    ]);
    // Merged into the word that has the phrase, there is nothing to ask.
    expect(questionsFor(next, learned, "Kestrel", "Castro")).toEqual([]);
  });

  test("a final Greek sigma is the same letter as any other", () => {
    expect(sameHeard("ΟΔΟΣ", "οδοσ")).toBe(true);
  });

  test("the marks of C++ and C# tell phrases apart", () => {
    expect(sameHeard("C", "C++")).toBe(false);
    expect(sameHeard("C#", "c++")).toBe(false);
    expect(sameHeard("C++", "c++ ")).toBe(true);
    expect(sameHeard("it's", "its")).toBe(true);
  });

  test("a number is the one that was written", () => {
    expect(sameHeard("1,5", "15")).toBe(false);
    expect(sameHeard("24/7", "247")).toBe(false);
    expect(sameHeard("and/or", "andor")).toBe(true);
    expect(sameHeard("take 10:30.", "Take-10:30")).toBe(true);
  });

  test("removeWords drops every named word from both lists", () => {
    let lists = addWord(empty, "Kubernetes", ["cooper netties"]);
    lists = addWord(lists, "Siobhan", ["shiv on"]);
    lists = addWord(lists, "Plain", []);
    expect(removeWords(lists, ["kubernetes", "Plain"])).toEqual({
      custom_words: ["Siobhan"],
      word_aliases: [{ word: "Siobhan", heard: ["shiv on"] }],
    });
  });
});

describe("buildEntries with learned entries", () => {
  const learned = (over: Record<string, unknown> = {}) => ({
    heard: "shiv on",
    meant: "Siobhan",
    stage: "Ask" as const,
    confirmed: 2,
    rejected: 0,
    mics: ["MacBook Pro Microphone"],
    apps: ["Slack"],
    ...over,
  });

  test("a learned phrase joins the heard list of its word, ignoring case", () => {
    const entries = buildEntries(
      {
        custom_words: ["siobhan"],
        word_aliases: [{ word: "siobhan", heard: ["shavon"] }],
      },
      [learned({ meant: "Siobhan" })],
    );
    expect(entries).toHaveLength(1);
    expect(entries[0].heard).toEqual(["shavon", "shiv on"]);
    expect(entries[0].learned?.stage).toBe("Ask");
  });

  test("a learned word that is not in the lists becomes an entry", () => {
    const entries = buildEntries(empty, [learned()]);
    expect(entries).toEqual([
      {
        word: "Siobhan",
        heard: ["shiv on"],
        replace: null,
        priority: "medium",
        ownPriority: null,
        learned: {
          stage: "Ask",
          confirmed: 2,
          rejected: 0,
          mics: ["MacBook Pro Microphone"],
          apps: ["Slack"],
          pairs: [{ heard: "shiv on", meant: "Siobhan" }],
        },
      },
    ]);
  });

  test("the best stage wins and counts, mics and apps combine", () => {
    const entries = buildEntries(empty, [
      learned({ stage: "Suggest", confirmed: 3, rejected: 1 }),
      learned({
        heard: "shivan",
        stage: "Auto",
        confirmed: 4,
        mics: ["MacBook Pro Microphone", "AirPods Pro"],
        apps: ["Mail"],
      }),
    ]);
    const l = entries[0].learned;
    expect(l?.stage).toBe("Auto");
    expect(l?.confirmed).toBe(7);
    expect(l?.rejected).toBe(1);
    expect(l?.mics).toEqual(["MacBook Pro Microphone", "AirPods Pro"]);
    expect(l?.apps).toEqual(["Slack", "Mail"]);
    expect(l?.pairs).toHaveLength(2);
    expect(entries[0].heard).toEqual(["shiv on", "shivan"]);
  });

  test("no learned entries leaves plain entries without a summary", () => {
    const entries = buildEntries({ custom_words: ["Zed"], word_aliases: [] });
    expect(entries[0].learned).toBeUndefined();
  });

  test("a learned pair for its own word is not a row", () => {
    const entries = buildEntries(empty, [
      learned({ heard: "so", meant: "So" }),
    ]);
    expect(entries).toEqual([]);
  });

  test("a learned word for a phrase another entry rewrites is a question", () => {
    const lists = {
      custom_words: ["Sure"],
      word_aliases: [{ word: "Sure", heard: ["so"] }],
    };
    const pair = learned({ heard: "so", meant: "Sew" });
    const entries = buildEntries(lists, [pair]);
    expect(entries.map((e) => [e.word, e.heard])).toEqual([["Sure", ["so"]]]);
    expect(learnedClashes(lists, [pair])).toEqual([
      { heard: "so", word: "Sew", current: ["Sure"] },
    ]);
    expect(learnedClashes(lists, [learned()])).toEqual([]);
  });

  test("edit stores the words the sentence needs, and drops them when cleared", () => {
    const lists = addWord(empty, "Redd", ["red"]);
    const tied = editWord(lists, "Redd", "Redd", ["red"], null, ["Rover"]);
    expect(tied.word_aliases).toEqual([
      { word: "Redd", heard: ["red"], only_with: ["Rover"] },
    ]);
    expect(buildEntries(tied)[0].onlyWith).toEqual(["Rover"]);
    const freed = editWord(tied, "Redd", "Redd", ["red"], null, []);
    expect(freed.word_aliases).toEqual([{ word: "Redd", heard: ["red"] }]);
    expect(buildEntries(freed)[0].onlyWith).toBeUndefined();
  });
});

describe("dictionary folders", () => {
  const f = (name: string, words: string[] = [], collapsed = false) => ({
    name,
    words,
    collapsed,
  });
  const entry = (word: string) => ({ word, heard: [], replace: null });

  test("new folders get the first free name", () => {
    let folders = createFolder([], "New Folder");
    expect(folders[0].name).toBe("New Folder");
    folders = createFolder(folders, "New Folder");
    folders = createFolder(folders, "new folder");
    expect(folders.map((x) => x.name)).toEqual([
      "New Folder",
      "New Folder 2",
      "new folder 3",
    ]);
    expect(uniqueFolderName(folders, "Names")).toBe("Names");
  });

  test("assign and move keep a word in one folder, ignoring case", () => {
    let folders = [f("A"), f("B")];
    folders = moveWordsToFolder(folders, ["Siobhan", "Kubernetes"], "A");
    expect(folderOf(folders, "siobhan")).toBe("A");
    folders = moveWordsToFolder(folders, ["siobhan"], "b");
    expect(folders[0].words).toEqual(["Kubernetes"]);
    expect(folders[1].words).toEqual(["siobhan"]);
    folders = moveWordsToFolder(folders, ["Kubernetes"], null);
    expect(folderOf(folders, "Kubernetes")).toBeNull();
  });

  test("deleting words removes them from their folder", () => {
    const folders = removeWordsFromFolders(
      [f("A", ["x", "y"]), f("B", ["z"])],
      ["X", "z"],
    );
    expect(folders.map((x) => x.words)).toEqual([["y"], []]);
  });

  test("renaming a word keeps its folder", () => {
    const folders = renameWordInFolders(
      [f("A", ["Kuber"]), f("B", ["Kubernetes"])],
      "Kuber",
      "Kubernetes",
    );
    expect(folders[0].words).toEqual(["Kubernetes"]);
    expect(folders[1].words).toEqual([]);
    const plain = [f("A", ["x"])];
    expect(renameWordInFolders(plain, "q", "r")).toBe(plain);
  });

  test("renaming a folder needs a unique, non-empty name", () => {
    const folders = [f("A", ["x"]), f("B")];
    expect(renameFolder(folders, "A", "  ")).toBe(folders);
    expect(renameFolder(folders, "A", "b")).toBe(folders);
    expect(renameFolder(folders, "A", "a")[0].name).toBe("a");
    expect(renameFolder(folders, "A", "Names")[0]).toEqual(f("Names", ["x"]));
  });

  test("deleting a folder frees its words and collapse is stored", () => {
    const folders = [f("A", ["x"]), f("B")];
    expect(deleteFolder(folders, "A")).toEqual([f("B")]);
    expect(setFolderCollapsed(folders, "B", true)[1].collapsed).toBe(true);
  });

  test("groups list folders A to Z, then unfiled words", () => {
    const shown = [entry("a"), entry("b"), entry("c")];
    const { groups, unfiled } = groupEntries(
      shown,
      [f("Zoo", ["a"]), f("Apps", ["b"], true), f("Empty")],
      false,
    );
    expect(groups.map((g) => g.folder.name)).toEqual(["Apps", "Empty", "Zoo"]);
    expect(groups.map((g) => g.expanded)).toEqual([false, true, true]);
    expect(unfiled.map((e) => e.word)).toEqual(["c"]);
  });

  test("filtering hides folders without matches and opens the rest", () => {
    const { groups, unfiled } = groupEntries(
      [entry("b")],
      [f("Zoo", ["a"]), f("Apps", ["b"], true), f("Empty")],
      true,
    );
    expect(groups).toHaveLength(1);
    expect(groups[0].folder.name).toBe("Apps");
    expect(groups[0].expanded).toBe(true);
    expect(unfiled).toEqual([]);
  });
});

describe("dictionary priorities", () => {
  const folders = normalizeFolders([
    {
      name: "Tech",
      words: ["Kubernetes", "Zed"],
      collapsed: false,
      priority: "low",
    },
  ]);

  test("a word's own priority beats its folder's, which beats Medium", () => {
    const meta = [{ word: "zed", priority: "high" as const }];
    expect(effectivePriority("Zed", meta, folders)).toBe("high");
    expect(effectivePriority("Kubernetes", meta, folders)).toBe("low");
    expect(effectivePriority("Siobhan", meta, folders)).toBe("medium");
  });

  test("entries carry their effective priority, origin and date", () => {
    const entries = buildEntries(
      { custom_words: ["Kubernetes", "Zed", "Siobhan"], word_aliases: [] },
      [],
      {
        meta: [{ word: "Zed", priority: "high", origin: "edits", added_at: 5 }],
        folders,
      },
    );
    const by = (w: string) => entries.find((e) => e.word === w)!;
    expect(by("Zed")).toMatchObject({
      priority: "high",
      ownPriority: "high",
      origin: "edits",
      addedAt: 5,
    });
    expect(by("Kubernetes")).toMatchObject({
      priority: "low",
      ownPriority: null,
    });
    expect(by("Siobhan").origin).toBeUndefined();
  });

  test("setting a priority adds a record, clearing it drops an empty one", () => {
    let meta = setPriorityFor([], ["Zed"], "low");
    expect(meta).toEqual([
      { word: "Zed", priority: "low", origin: null, added_at: null },
    ]);
    meta = noteOrigin(meta, "zed", "you", 9);
    expect(meta[0]).toMatchObject({
      priority: "low",
      origin: "you",
      added_at: 9,
    });
    expect(noteOrigin(meta, "Zed", "ask", 11)[0].origin).toBe("you");
    expect(setPriorityFor(meta, ["Zed"], null)).toHaveLength(1);
    expect(
      setPriorityFor(setPriorityFor([], ["A"], "high"), ["A"], null),
    ).toEqual([]);
  });

  test("a rename keeps the record and a delete drops it", () => {
    const meta = setPriorityFor([], ["Zed"], "high");
    expect(renameMeta(meta, "Zed", "Zed2")[0]).toMatchObject({
      word: "Zed2",
      priority: "high",
    });
    expect(removeMeta(meta, ["zed"])).toEqual([]);
  });

  test("sorting by priority is stable and can put Low first", () => {
    const entries = buildEntries(
      { custom_words: ["A", "B", "C", "D"], word_aliases: [] },
      [],
      {
        meta: [
          { word: "C", priority: "high" },
          { word: "A", priority: "low" },
        ],
      },
    );
    expect(sortByPriority(entries, false).map((e) => e.word)).toEqual([
      "C",
      "B",
      "D",
      "A",
    ]);
    expect(sortByPriority(entries, true).map((e) => e.word)).toEqual([
      "A",
      "B",
      "D",
      "C",
    ]);
  });

  test("a folder default is set and cleared, and only written when set", () => {
    const base = normalizeFolders([
      { name: "Tech", words: [], collapsed: false },
    ]);
    expect(base[0]).not.toHaveProperty("priority");
    const set = setFolderPriority(base, "tech", "high");
    expect(set[0].priority).toBe("high");
    expect(setFolderPriority(set, "Tech", null)[0]).not.toHaveProperty(
      "priority",
    );
  });
});

describe("folder icons and bulk collapse", () => {
  const base = normalizeFolders([
    { name: "Tech", words: [], collapsed: false },
    { name: "Home", words: [], collapsed: true, icon: "🏠" },
  ]);

  test("an icon is set, kept by normalize, and cleared by null", () => {
    expect(base[0]).not.toHaveProperty("icon");
    expect(base[1].icon).toBe("🏠");
    const set = setFolderIcon(base, "tech", "🚀");
    expect(set[0].icon).toBe("🚀");
    expect(set[1]).toBe(base[1]);
    expect(setFolderIcon(set, "Tech", null)[0]).not.toHaveProperty("icon");
  });

  test("every folder is collapsed or expanded at once", () => {
    expect(setAllFoldersCollapsed(base, true).map((f) => f.collapsed)).toEqual([
      true,
      true,
    ]);
    expect(setAllFoldersCollapsed(base, false).map((f) => f.collapsed)).toEqual(
      [false, false],
    );
    expect(setAllFoldersCollapsed([], true)).toEqual([]);
  });
});

describe("dictionary conflicts", () => {
  const loop = {
    custom_words: ["post grass", "Postgres"],
    word_aliases: [
      { word: "post grass", heard: ["Postgres"] },
      { word: "Postgres", heard: ["Post Grass"] },
    ],
  };

  test("the post grass and Postgres loop is found from both sides", () => {
    const found = findConflicts(loop);
    expect(found).toHaveLength(2);
    expect(conflictsOf(found, "post grass")).toHaveLength(2);
    expect(conflictPairs(found)).toHaveLength(1);
    expect(conflictPairs(found)[0]).toMatchObject({
      first: "post grass",
      second: "Postgres",
    });
  });

  test("Sun Dial and Sun-Dial are the same word", () => {
    const found = findConflicts({
      custom_words: ["Sun Dial", "Sun-Dial"],
      word_aliases: [],
    });
    expect(found).toEqual([
      { kind: "same", entry: "Sun Dial", other: "Sun-Dial" },
    ]);
    // Case alone is one entry; a phrase equal to its own word is nothing.
    expect(
      findConflicts({ custom_words: ["Rust", "rust"], word_aliases: [] }),
    ).toEqual([]);
    expect(
      findConflicts({
        custom_words: ["Rust"],
        word_aliases: [{ word: "Rust", heard: ["rust"] }],
      }),
    ).toEqual([]);
  });

  test("a heard phrase equal to any custom word conflicts", () => {
    const found = findConflicts({
      custom_words: ["Kubernetes"],
      word_aliases: [{ word: "Siobhan", heard: ["kubernetes"] }],
    });
    expect(found).toEqual([
      {
        kind: "heard",
        entry: "Siobhan",
        other: "Kubernetes",
        heard: "kubernetes",
      },
    ]);
  });

  test("a rename onto another entry is a clash, not a loss", () => {
    const lists = {
      custom_words: ["Redd", "Rover"],
      word_aliases: [{ word: "Rover", heard: ["rowver"] }],
    };
    expect(editConflict(lists, "Redd", "rover", [])).toEqual({
      kind: "exists",
      other: "Rover",
    });
    // Its own name, or a new one, is free.
    expect(editConflict(lists, "Redd", "REDD", [])).toBeNull();
    expect(editConflict(lists, "Redd", "Rudd", ["redd"])).toBeNull();
    // Renamed to a phrase it gives up.
    expect(editConflict(lists, "Rover", "rowver", [])).toBeNull();
  });

  test("a proposed entry is checked against the others", () => {
    const lists = {
      custom_words: ["Postgres", "Sun Dial"],
      word_aliases: [{ word: "Postgres", heard: ["Post Grass"] }],
    };
    expect(proposedConflict(lists, "post grass", [])).toEqual({
      kind: "replaced",
      other: "Postgres",
    });
    expect(proposedConflict(lists, "Zed", ["postgres"])).toEqual({
      kind: "isWord",
      other: "Postgres",
    });
    expect(proposedConflict(lists, "Sun-Dial", [])).toEqual({
      kind: "same",
      other: "Sun Dial",
    });
    expect(proposedConflict(lists, "Zed", ["zedd"])).toBeNull();
    // Re-adding a word is a merge into itself, not a conflict.
    expect(proposedConflict(lists, "postgres", ["post gras"])).toBeNull();
  });

  test("merging folds the new word and phrases into the existing entry", () => {
    const lists = {
      custom_words: ["Sun Dial"],
      word_aliases: [{ word: "Sun Dial", heard: ["son dial"] }],
    };
    expect(mergeAdds(lists, "Sun Dial", "Sun-Dial", ["sun dyal"])).toBe(true);
    const merged = mergeInto(lists, "Sun Dial", "Sun-Dial", ["sun dyal"]);
    expect(merged.custom_words).toEqual(["Sun Dial"]);
    expect(merged.word_aliases[0].heard).toEqual([
      "son dial",
      "Sun-Dial",
      "sun dyal",
    ]);
  });

  test("a High entry reads Always unless it chose When Unsure", () => {
    const everyday = new Set(["sea glass"]);
    const entry = (priority: "high" | "medium", replace: any = null) => ({
      priority,
      replace,
      heard: ["sea glass"],
    });
    expect(replaceMode(entry("medium"), everyday)).toBe("when_unsure");
    expect(replaceMode(entry("high"), everyday)).toBe("always");
    expect(replaceMode(entry("high", "when_unsure"), everyday)).toBe(
      "when_unsure",
    );
    expect(replaceMode(entry("medium", "always"), everyday)).toBe("always");
  });

  test("each phrase of an entry without a mode has its own rule", () => {
    const everyday = new Set(["sea glass"]);
    const entry = {
      priority: "medium" as const,
      replace: null,
      heard: ["Sea glass", "zorp"],
    };
    expect(unsurePhrases(entry, everyday)).toEqual(["Sea glass"]);
    expect(replaceMode(entry, everyday)).toBe("always");
    const high = { ...entry, priority: "high" as const };
    expect(unsurePhrases(high, everyday)).toEqual([]);
    const chosen = { ...entry, replace: "always" as const };
    expect(unsurePhrases(chosen, everyday)).toEqual([]);
  });

  test("a merge that would add nothing is not offered", () => {
    const lists = {
      custom_words: ["Postgres"],
      word_aliases: [{ word: "Postgres", heard: ["Post Grass"] }],
    };
    expect(mergeAdds(lists, "Postgres", "post grass", [])).toBe(false);
    expect(mergeAdds(lists, "Postgres", "post grass", ["post grass"])).toBe(
      false,
    );
    expect(mergeAdds(lists, "Postgres", "post grass", ["pos grass"])).toBe(
      true,
    );
  });

  test("resolving keeps one entry and folds the other into it", () => {
    const [pair] = conflictPairs(findConflicts(loop));
    const keepOther = resolveConflict(loop, pair, "second");
    expect(keepOther.custom_words).toEqual(["Postgres"]);
    expect(findConflicts(keepOther)).toEqual([]);
    // "post grass" is already heard, ignoring case, so nothing is added twice.
    expect(keepOther.word_aliases[0].heard).toEqual(["Post Grass"]);
    const keepThis = resolveConflict(loop, pair, "first");
    expect(keepThis.custom_words).toEqual(["post grass"]);
    expect(findConflicts(keepThis)).toEqual([]);
    expect(keepThis.word_aliases[0].heard).toEqual(["Postgres"]);
    // A phrase that was only learned for the entry that goes is kept too.
    const learned = [
      {
        heard: "pose grass",
        meant: pair.first,
        stage: "auto",
        confirmed: 5,
        rejected: 0,
        mics: [],
        apps: [],
      } as never,
    ];
    const carried = resolveConflict(loop, pair, "second", learned);
    expect(carried.word_aliases[0].heard).toEqual(["Post Grass", "pose grass"]);
  });
});

describe("learned words in an edit", () => {
  const pair = (heard: string, meant: string) => ({
    heard,
    meant,
    stage: "Ask" as const,
    confirmed: 1,
    rejected: 0,
    mics: [],
    apps: [],
  });
  const lists = { custom_words: ["Vantle"], word_aliases: [] };
  const learned = [pair("zorp", "Quill"), pair("vant", "Vantle")];

  test("a phrase learned since the row was drawn goes along", () => {
    const entry = buildEntries(lists, [])[0];
    expect(learnedSince(lists, entry, learned)).toEqual(["vant"]);
    const drawn = buildEntries(lists, learned).find((e) => e.word === "Vantle");
    expect(learnedSince(lists, drawn, learned)).toEqual([]);
    expect(learnedSince(lists, undefined, learned)).toEqual([]);
  });

  test("Set Replacement covers every phrase the row shows", () => {
    const saved = addWord(lists, "Vantle", ["van till"]);
    const shown = buildEntries(saved, learned);
    expect(
      setReplaceFor(saved, ["Vantle"], "always", shown).word_aliases,
    ).toEqual([
      { word: "Vantle", heard: ["van till", "vant"], replace: "always" },
    ]);
  });

  test("a rename onto a learned-only word clashes", () => {
    expect(editConflict(lists, "Vantle", "quill", [], learned)).toEqual({
      kind: "exists",
      other: "Quill",
    });
    expect(editConflict(lists, "Vantle", "VANTLE", [], learned)).toBeNull();
  });

  test("a removed phrase or a rename leaves no learned pair behind", () => {
    const entry = buildEntries(lists, learned).find(
      (e) => e.word === "Vantle",
    )!;
    const old = [{ heard: "vant", meant: "Vantle" }];
    expect(staleLearnedPairs(entry, learned, "Vantle", ["Vant"])).toEqual([]);
    expect(staleLearnedPairs(entry, learned, "Vantle", [])).toEqual(old);
    expect(
      staleLearnedPairs(entry, learned, "Brisket", ["vant"]),
    ).toMatchObject(old);
  });
});
