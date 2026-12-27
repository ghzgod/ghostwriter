import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  commands,
  events,
  type HistoryEntry,
  type HistoryUpdatePayload,
} from "@/bindings";
import { notify } from "@/stores/noticeStore";

const PAGE_SIZE = 30;

interface Page {
  entries: HistoryEntry[];
  has_more: boolean;
}

type PageResult =
  | { status: "ok"; data: Page }
  | { status: "error"; error: unknown };

interface Options {
  /** Loads one page of entries older than `cursor` (null for the first page). */
  fetchPage: (cursor: number | null, limit: number) => Promise<PageResult>;
  /** Whether a newly added entry belongs on this page. */
  accepts: (entry: HistoryEntry) => boolean;
  /** Re-attach the scroll observer when the entry count changes. */
  reobserveOnGrowth?: boolean;
  /** When this changes (a search query, say) the list reloads from page 1. */
  resetKey?: string;
  /**
   * Keeps the unfiltered list (empty `resetKey`) between visits under this
   * name, so the page opens on it instead of a loading line that the list
   * then pushes down. It's read again quietly on each visit.
   */
  cacheKey?: string;
}

const cache = new Map<string, Page>();

/** One page, or null when it couldn't be read. */
export const readPage = async (
  request: () => Promise<PageResult>,
): Promise<Page | null> => {
  try {
    const result = await request();
    if (result.status === "ok") return result.data;
    console.error("Failed to load entries:", result.error);
  } catch (error) {
    console.error("Failed to load entries:", error);
  }
  return null;
};

/** A newly matching edit belongs at its ID, unless it is on a later page. */
export const applyUpdate = (
  entries: HistoryEntry[],
  updated: HistoryEntry,
  accepts: (entry: HistoryEntry) => boolean,
  hasMore = false,
): HistoryEntry[] => {
  const index = entries.findIndex((entry) => entry.id === updated.id);
  if (!accepts(updated))
    return index < 0 ? entries : entries.filter((e) => e.id !== updated.id);
  if (index >= 0)
    return entries.map((entry, i) => (i === index ? updated : entry));
  const position = entries.findIndex((entry) => entry.id < updated.id);
  if (position < 0) return hasMore ? entries : [...entries, updated];
  return [...entries.slice(0, position), updated, ...entries.slice(position)];
};

export const applyEvent = (
  entries: HistoryEntry[],
  payload: HistoryUpdatePayload,
  accepts: Options["accepts"],
  hasMore: boolean,
) => {
  switch (payload.action) {
    case "added":
    case "updated":
      return applyUpdate(
        entries,
        payload.entry,
        accepts,
        payload.action === "updated" && hasMore,
      );
    case "deleted":
      return entries.filter((entry) => entry.id !== payload.id);
    // Already shown optimistically; this keeps an older page from undoing it.
    case "toggled":
      return entries.map((entry) =>
        entry.id === payload.id ? { ...entry, saved: payload.saved } : entry,
      );
  }
};

/** Reads the first page of History and of Transcribe Files at startup. */
export const preloadHistory = async () => {
  const [history, files] = await Promise.all([
    commands.getHistoryEntries(null, PAGE_SIZE, null).catch(() => null),
    commands.getFileTranscriptions(null, PAGE_SIZE).catch(() => null),
  ]);
  if (history?.status === "ok") cache.set("history", history.data);
  if (files?.status === "ok") cache.set("files", files.data);
};

/**
 * A paged, infinitely scrolling list of history entries that stays in step
 * with the backend's add, update and delete events.
 */
export const useHistoryFeed = ({
  fetchPage,
  accepts,
  reobserveOnGrowth = false,
  resetKey = "",
  cacheKey,
}: Options) => {
  const { t } = useTranslation();
  const cached = cacheKey && !resetKey ? cache.get(cacheKey) : undefined;
  const [entries, setEntries] = useState<HistoryEntry[]>(cached?.entries ?? []);
  const [loading, setLoading] = useState(!cached);
  const [hasMore, setHasMore] = useState(cached?.has_more ?? true);
  // The first page couldn't be read, which isn't the same as having none.
  const [failed, setFailed] = useState(false);
  const sentinelRef = useRef<HTMLDivElement>(null);
  // Which `resetKey` is wanted now, and which one the entries answer.
  const resetKeyRef = useRef(resetKey);
  const shownKeyRef = useRef(resetKey);
  resetKeyRef.current = resetKey;
  const entriesRef = useRef<HistoryEntry[]>([]);
  const loadingRef = useRef(false);
  const moreRef = useRef(hasMore);
  const duringLoad = useRef<HistoryUpdatePayload[]>([]);
  // Stars being saved: `stored` is what the last answer said, `wanted` what the
  // clicks since ask for.
  const stars = useRef(new Map<number, { stored: boolean; wanted: boolean }>());
  const fetchRef = useRef(fetchPage);
  const acceptsRef = useRef(accepts);
  // Counts first-page loads, so a slow answer for an old query is dropped.
  const generationRef = useRef(0);
  fetchRef.current = fetchPage;
  acceptsRef.current = accepts;

  // Keep ref in sync for use in the IntersectionObserver callback
  useEffect(() => {
    entriesRef.current = entries;
  }, [entries]);

  useEffect(() => {
    if (cacheKey && !resetKey && !loading && !failed)
      cache.set(cacheKey, { entries, has_more: hasMore });
  }, [cacheKey, resetKey, loading, failed, entries, hasMore]);

  const loadPage = useCallback(async (cursor?: number, quiet = false) => {
    const isFirstPage = cursor === undefined;
    if (!isFirstPage && loadingRef.current) return;
    loadingRef.current = true;
    duringLoad.current = [];
    if (isFirstPage) generationRef.current += 1;
    const generation = generationRef.current;
    if (isFirstPage && !quiet) setLoading(true);
    if (isFirstPage) setFailed(false);
    const key = resetKeyRef.current;
    const page = await readPage(() =>
      fetchRef.current(cursor ?? null, PAGE_SIZE),
    );
    if (generation !== generationRef.current) return;
    // The database snapshot can predate an edit or deletion we already
    // displayed. Reapply those events to this response in delivery order.
    const changes = duringLoad.current;
    const saving = stars.current;
    duringLoad.current = [];
    if (page) {
      const { entries: newEntries, has_more } = page;
      const accepts = acceptsRef.current;
      moreRef.current = has_more;
      shownKeyRef.current = key;
      setEntries((prev) => {
        const known = new Set(prev.map((entry) => entry.id));
        const rows = isFirstPage
          ? newEntries
          : [...prev, ...newEntries.filter((e) => !known.has(e.id))];
        const shown = changes.reduce(
          (list, change) => applyEvent(list, change, accepts, has_more),
          rows,
        );
        return shown.map((entry) => {
          const star = saving.get(entry.id);
          return star ? { ...entry, saved: star.wanted } : entry;
        });
      });
      setHasMore(has_more);
    } else if (isFirstPage) {
      // Another search's matches would pass for this one's.
      if (shownKeyRef.current !== key) setEntries([]);
      setFailed(true);
    }
    setLoading(false);
    loadingRef.current = false;
  }, []);

  const reload = useCallback(() => {
    void loadPage();
  }, [loadPage]);

  // Shown at once, and saved one click at a time.
  const toggleSaved = useCallback(
    async (id: number) => {
      const show = (saved: boolean) =>
        setEntries((prev) =>
          prev.map((entry) => (entry.id === id ? { ...entry, saved } : entry)),
        );
      const saving = stars.current.get(id);
      if (saving) {
        saving.wanted = !saving.wanted;
        show(saving.wanted);
        return;
      }
      const shown = entriesRef.current.find((entry) => entry.id === id);
      if (!shown) return;
      const star = { stored: shown.saved, wanted: !shown.saved };
      stars.current.set(id, star);
      show(star.wanted);
      while (star.wanted !== star.stored) {
        const asked = star.wanted;
        try {
          const result = await commands.setHistoryEntrySaved(id, asked);
          if (result.status !== "ok") throw result.error;
          star.stored = asked;
          // A page that is on its way can be older than this, and the event for
          // it can be lost.
          if (loadingRef.current)
            duringLoad.current.push({ action: "toggled", id, saved: asked });
        } catch (error) {
          console.error("Failed to change the star of an entry:", error);
          // Clicked back since: it already is what is asked for.
          if (star.wanted !== asked) break;
          star.wanted = star.stored;
          notify({ title: t("settings.history.starError") });
        }
      }
      stars.current.delete(id);
      show(star.stored);
    },
    [t],
  );

  // The first run is the initial load; a later change of `resetKey` swaps the
  // list in place, without flashing the loading line.
  const firstRun = useRef(true);
  const startedCached = useRef(!!cached);
  useEffect(() => {
    const quiet = !firstRun.current || startedCached.current;
    firstRun.current = false;
    void loadPage(undefined, quiet);
  }, [loadPage, resetKey]);

  const count = reobserveOnGrowth ? entries.length : 0;
  useEffect(() => {
    if (loading) return;
    const sentinel = sentinelRef.current;
    if (!sentinel || !hasMore) return;
    const observer = new IntersectionObserver(
      (observed) => {
        if (observed[0].isIntersecting) {
          const last = entriesRef.current[entriesRef.current.length - 1];
          if (last) void loadPage(last.id);
        }
      },
      { threshold: 0 },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [loading, hasMore, loadPage, count]);

  useEffect(() => {
    const unlisten = events.historyUpdatePayload.listen(({ payload }) => {
      if (loadingRef.current) duringLoad.current.push(payload);
      // An earlier click's; what the newest one asks for is already shown.
      if (payload.action === "toggled" && stars.current.has(payload.id)) return;
      const accepts = acceptsRef.current;
      const more = moreRef.current;
      setEntries((prev) => applyEvent(prev, payload, accepts, more));
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  return {
    entries,
    setEntries,
    loading,
    failed,
    hasMore,
    sentinelRef,
    reload,
    toggleSaved,
  };
};
