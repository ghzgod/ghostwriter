import { useCallback, useEffect, useRef, useState } from "react";
import { commands, events, type HistoryEntry } from "@/bindings";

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

/** The list after an entry changed: one that no longer belongs leaves it. */
export const applyUpdate = (
  entries: HistoryEntry[],
  updated: HistoryEntry,
  accepts: (entry: HistoryEntry) => boolean,
): HistoryEntry[] =>
  accepts(updated)
    ? entries.map((e) => (e.id === updated.id ? updated : e))
    : entries.filter((e) => e.id !== updated.id);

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
    if (isFirstPage) generationRef.current += 1;
    const generation = generationRef.current;
    if (isFirstPage && !quiet) setLoading(true);
    if (isFirstPage) setFailed(false);
    const key = resetKeyRef.current;
    const page = await readPage(() =>
      fetchRef.current(cursor ?? null, PAGE_SIZE),
    );
    if (generation !== generationRef.current) return;
    if (page) {
      const { entries: newEntries, has_more } = page;
      shownKeyRef.current = key;
      setEntries((prev) => {
        if (isFirstPage) return newEntries;
        const known = new Set(prev.map((entry) => entry.id));
        return [...prev, ...newEntries.filter((e) => !known.has(e.id))];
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
      if (payload.action === "added") {
        if (!acceptsRef.current(payload.entry)) return;
        setEntries((prev) => [
          payload.entry,
          ...prev.filter((entry) => entry.id !== payload.entry.id),
        ]);
      } else if (payload.action === "updated") {
        setEntries((prev) =>
          applyUpdate(prev, payload.entry, acceptsRef.current),
        );
      } else if (payload.action === "deleted") {
        // Retention pruning removes rows the page still shows. Filtering is
        // idempotent, so a row already dropped optimistically is unaffected.
        setEntries((prev) => prev.filter((e) => e.id !== payload.id));
      }
      // "toggled" is handled by the optimistic update only.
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
  };
};
