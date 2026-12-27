import { describe, expect, spyOn, test } from "bun:test";
import type { HistoryEntry } from "@/bindings";
import { matchesQuery } from "@/components/settings/history/searchMatches";
import { applyEvent, applyUpdate, readPage } from "@/hooks/useHistoryFeed";

const entry = (id: number, text: string) =>
  ({ id, transcription_text: text }) as HistoryEntry;
const accepts = (e: HistoryEntry) =>
  matchesQuery(e.transcription_text, "apple");

describe("applyUpdate", () => {
  const list = [entry(2, "apple pie"), entry(1, "apple tart")];

  test("an edit that removes the match takes the entry out", () => {
    const next = applyUpdate(list, entry(2, "pear pie"), accepts);
    expect(next.map((e) => e.id)).toEqual([1]);
  });

  test("an edit can enter the search without skipping unloaded rows", () => {
    const partial = [entry(9, "apple"), entry(7, "apple")];
    const inserted = applyUpdate(partial, entry(8, "APPle"), accepts, true);
    expect(inserted.map((e) => e.id)).toEqual([9, 8, 7]);
    expect(applyUpdate(partial, entry(1, "apple"), accepts, true)).toEqual(
      partial,
    );
    expect(applyUpdate([], entry(1, "apple"), accepts, false)).toHaveLength(1);
  });

  test("an edit that keeps the match replaces the entry in place", () => {
    const next = applyUpdate(list, entry(1, "APPLE cake"), accepts);
    expect(next.map((e) => e.transcription_text)).toEqual([
      "apple pie",
      "APPLE cake",
    ]);
  });
});

describe("applyEvent", () => {
  test("a star set during a refresh is applied to the older rows", () => {
    const older = [{ ...entry(1, "apple"), saved: false }];
    const next = applyEvent(
      older,
      { action: "toggled", id: 1, saved: true },
      accepts,
      false,
    );
    expect(next[0].saved).toBe(true);
  });
});

describe("readPage", () => {
  const page = { entries: [], has_more: false };

  test("an empty history is a page, a failed read is null", async () => {
    spyOn(console, "error").mockImplementation(() => {});
    expect(await readPage(async () => ({ status: "ok", data: page }))).toEqual(
      page,
    );
    expect(
      await readPage(async () => ({ status: "error", error: "locked" })),
    ).toBeNull();
    expect(
      await readPage(async () => {
        throw new Error("bridge down");
      }),
    ).toBeNull();
  });
});
