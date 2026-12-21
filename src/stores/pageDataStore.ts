import { create } from "zustand";
import {
  commands,
  events,
  type LearnedEntry,
  type PowerStatus,
  type RecentWordChange,
  type RetiredModel,
  type WordCount,
} from "@/bindings";
import { listen } from "@tauri-apps/api/event";
import { preloadHistory } from "@/hooks/useHistoryFeed";

/**
 * Backend answers that decide whether a settings row is drawn at all. Each
 * page is mounted fresh when it opens, so a row that waited for its own answer
 * would appear a moment after the page and push everything below it. These
 * are read once at startup and kept here, so every page draws complete in its
 * first frame; a page still asks again when it opens and updates in place.
 */
interface PageDataStore {
  isLaptop: boolean;
  power: PowerStatus | null;
  retiredModels: RetiredModel[];
  /** Input channels by microphone name. Unknown counts as one. */
  channels: Record<string, number>;
  dictionaryCounts: WordCount[];
  /** Everyday phrases, lowercase. */
  everydayAliases: string[];
  /** Newest first. */
  recentWordChanges: RecentWordChange[];
  learned: LearnedEntry[];

  loadIsLaptop: () => Promise<void>;
  loadPower: () => Promise<void>;
  loadRetiredModels: () => Promise<void>;
  loadChannels: (microphone: string | null | undefined) => Promise<void>;
  loadDictionaryStats: () => Promise<void>;
  loadLearned: () => Promise<void>;
}

const WEEK_MS = 7 * 24 * 60 * 60 * 1000;

/** The name the backend knows the system default microphone by. */
export const deviceName = (microphone: string | null | undefined) =>
  !microphone || microphone === "Default" ? "default" : microphone;

export const usePageDataStore = create<PageDataStore>()((set) => ({
  isLaptop: false,
  power: null,
  retiredModels: [],
  channels: {},
  dictionaryCounts: [],
  everydayAliases: [],
  recentWordChanges: [],
  learned: [],

  loadIsLaptop: async () => {
    try {
      const result = await commands.isLaptop();
      set({ isLaptop: result.status === "ok" && result.data });
    } catch {
      set({ isLaptop: false });
    }
  },

  loadPower: async () => {
    try {
      set({ power: await commands.getPowerState() });
    } catch {
      // Keeps the last known state.
    }
  },

  loadRetiredModels: async () => {
    try {
      const retired = await commands.getRetiredModels();
      set({ retiredModels: Array.isArray(retired) ? retired : [] });
    } catch {
      set({ retiredModels: [] });
    }
  },

  loadChannels: async (microphone) => {
    const name = deviceName(microphone);
    try {
      const result = await commands.getMicrophoneChannels(name);
      if (result.status === "ok")
        set((s) => ({ channels: { ...s.channels, [name]: result.data } }));
    } catch {
      // Unknown stays one channel.
    }
  },

  // A backend that doesn't know these commands yet leaves the lists empty.
  loadDictionaryStats: async () => {
    const [counts, everyday, recent] = await Promise.all([
      commands.getDictionaryCounts().catch(() => null),
      commands.getEverydayAliases().catch(() => null),
      commands.getRecentWordChanges(Date.now() - WEEK_MS).catch(() => null),
    ]);
    set({
      dictionaryCounts:
        counts?.status === "ok" && Array.isArray(counts.data)
          ? counts.data
          : [],
      everydayAliases: Array.isArray(everyday)
        ? everyday.map((p) => p.toLowerCase())
        : [],
      recentWordChanges:
        recent?.status === "ok" && Array.isArray(recent.data)
          ? [...recent.data].sort((x, y) => y.timestamp - x.timestamp)
          : [],
    });
  },

  loadLearned: async () => {
    try {
      const result = await commands.getLearnedEntries();
      set({ learned: Array.isArray(result) ? result : [] });
    } catch {
      set({ learned: [] });
    }
  },
}));

/** Longest the window waits for these before showing anyway. */
const PRELOAD_CAP_MS = 1500;

let preloaded: Promise<void> | null = null;

/**
 * Reads everything above except microphone channels, once. Asking a
 * microphone about its channels can raise the macOS permission prompt, so
 * that waits for `preloadMicrophone`, after permissions are settled.
 */
export const preloadPageData = (): Promise<void> => {
  if (!preloaded) {
    const s = usePageDataStore.getState();
    preloaded = Promise.all([
      s.loadIsLaptop(),
      s.loadPower(),
      s.loadRetiredModels(),
      s.loadDictionaryStats(),
      s.loadLearned(),
      preloadHistory(),
    ]).then(() => undefined);
    // Kept current between visits, so opening a page never brings news.
    void events.historyUpdatePayload.listen(() => {
      void usePageDataStore.getState().loadDictionaryStats();
    });
    void listen("model-state-changed", () => {
      void usePageDataStore.getState().loadRetiredModels();
    });
  }
  return preloaded;
};

/** Reads the selected microphone's channel count. */
export const preloadMicrophone = async () => {
  try {
    const result = await commands.getAppSettings();
    if (result.status === "ok")
      await usePageDataStore
        .getState()
        .loadChannels(result.data.selected_microphone ?? null);
  } catch {
    // Unknown stays one channel.
  }
};

/** Resolves when `work` is done, or after the cap, whichever comes first. */
export const capped = (work: Promise<unknown>) =>
  Promise.race([
    work.then(() => undefined),
    new Promise<void>((done) => setTimeout(done, PRELOAD_CAP_MS)),
  ]);
