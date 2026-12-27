import type { TFunction } from "i18next";
import { commands, type HistoryEntry } from "@/bindings";
import { notify } from "@/stores/noticeStore";

/**
 * How long a star stays off on screen before that is saved. Without a star the
 * next cleanup may erase the audio, so one that comes right back is never
 * taken off at all.
 */
const CALM_MS = 1000;

/**
 * A star being saved: `stored` is what the last answer said, `wanted` what the
 * clicks since ask for, `clicked` when the last of them was.
 */
interface Saving {
  stored: boolean;
  wanted: boolean;
  clicked: number;
}

type Watcher = (id: number, saved: boolean) => void;

// Kept outside the pages, which can close and open again while a save runs.
const saving = new Map<number, Saving>();
const watchers = new Set<Watcher>();

/** Calls `watcher` for each star that has to be shown on or off. */
export const watchStars = (watcher: Watcher) => {
  watchers.add(watcher);
  return () => {
    watchers.delete(watcher);
  };
};

const show = (id: number, saved: boolean) =>
  watchers.forEach((watcher) => watcher(id, saved));

export const setStar = (
  entries: HistoryEntry[],
  id: number,
  saved: boolean,
): HistoryEntry[] =>
  entries.map((entry) => (entry.id === id ? { ...entry, saved } : entry));

/** Rows from the backend can be older than the clicks still being saved. */
export const withStars = (entries: HistoryEntry[]): HistoryEntry[] =>
  entries.map((entry) => {
    const star = saving.get(entry.id);
    return star && star.wanted !== entry.saved
      ? { ...entry, saved: star.wanted }
      : entry;
  });

/** Changes a star at once on screen, and saves one click at a time. */
export const toggleStar = async (id: number, shown: boolean, t: TFunction) => {
  const running = saving.get(id);
  if (running) {
    running.wanted = !running.wanted;
    running.clicked = performance.now();
    show(id, running.wanted);
    return;
  }
  const star: Saving = {
    stored: shown,
    wanted: !shown,
    clicked: performance.now(),
  };
  saving.set(id, star);
  show(id, star.wanted);
  while (star.wanted !== star.stored) {
    const asked = star.wanted;
    const early = asked ? 0 : star.clicked + CALM_MS - performance.now();
    if (early > 0) {
      await new Promise((done) => setTimeout(done, early));
      continue;
    }
    try {
      const result = await commands.setHistoryEntrySaved(id, asked);
      if (result.status !== "ok") throw result.error;
      star.stored = asked;
    } catch (error) {
      console.error("Failed to change the star of an entry:", error);
      // Clicked back since: it already is what is asked for.
      if (star.wanted !== asked) break;
      star.wanted = star.stored;
      notify({ title: t("settings.history.starError") });
    }
  }
  saving.delete(id);
  show(id, star.stored);
};
