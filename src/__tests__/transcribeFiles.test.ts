import { beforeEach, describe, expect, mock, spyOn, test } from "bun:test";

type Answer =
  | { status: "ok" }
  | { status: "error"; error: "unreadable" | "too_long" | "not_added" };
const ok: Answer = { status: "ok" };
const bad: Answer = { status: "error", error: "unreadable" };

const transcribeFile = mock(async (_path: string): Promise<Answer> => ok);
let picked: string[] = [];

mock.module("@/bindings", () => ({
  commands: { transcribeFile },
  events: {},
}));
mock.module("@/i18n", () => ({
  default: {
    t: (key: string, values?: { name?: string }) =>
      values?.name ? `${key}:${values.name}` : key,
  },
}));
mock.module("@tauri-apps/plugin-dialog", () => ({
  open: async () => picked,
}));

const { transcribeFiles, pickAndTranscribeFiles, useFileReadsStore } =
  await import("@/components/settings/history/transcribeFiles");
const { useNoticeStore } = await import("@/stores/noticeStore");

const calls = () => transcribeFile.mock.calls.map((call) => call[0]);
const pending = () => useFileReadsStore.getState().reads;
const footer = () => useNoticeStore.getState().local.map((n) => n.title);
const toasts = () => useNoticeStore.getState().toasts;
const answers = (byPath: Record<string, Answer | Error>) =>
  transcribeFile.mockImplementation(async (path: string) => {
    const answer = byPath[path] ?? ok;
    if (answer instanceof Error) throw answer;
    return answer;
  });

const UNSUPPORTED = "settings.history.fileUnsupported";
const NOT_ADDED = "settings.history.fileNotAdded";

beforeEach(() => {
  transcribeFile.mockReset();
  answers({});
  useFileReadsStore.setState({ reads: [] });
  useNoticeStore.setState({ local: [], toasts: [], panelOpen: false });
  spyOn(console, "error").mockImplementation(() => {});
});

describe("transcribeFiles", () => {
  test("a thrown call doesn't stop the batch or strand a row", async () => {
    answers({ "/media/one.wav": new Error("bridge down") });
    const paths = ["/media/one.wav", "/media/two.wav", "/media/three.wav"];
    expect(await transcribeFiles(paths)).toBe(2);
    expect(calls()).toEqual(paths);
    expect(pending()).toEqual([]);
    expect(footer()).toEqual([`${NOT_ADDED}:one.wav`]);
    expect(toasts()).toEqual(["file:/media/one.wav"]);
  });

  test("an error answer names the file as unreadable", async () => {
    answers({ "/media/one.wav": bad });
    expect(await transcribeFiles(["/media/one.wav"])).toBe(0);
    expect(footer()).toEqual([`${UNSUPPORTED}:one.wav`]);
  });

  test("a readable file that isn't added says so, not unreadable", async () => {
    answers({
      "/media/one.wav": { status: "error", error: "not_added" },
      "/media/two.wav": { status: "error", error: "too_long" },
    });
    expect(await transcribeFiles(["/media/one.wav", "/media/two.wav"])).toBe(0);
    expect(footer().sort()).toEqual([
      `${NOT_ADDED}:one.wav`,
      "settings.history.fileTooLong:two.wav",
    ]);
  });

  test("a mixed batch counts only what was added", async () => {
    answers({
      "/media/two.wav": bad,
      "/media/three.wav": new Error("bridge down"),
    });
    const added = await transcribeFiles([
      "/media/one.wav",
      "/media/two.wav",
      "/media/three.wav",
    ]);
    expect(added).toBe(1);
    expect(pending()).toEqual([]);
    expect(footer().sort()).toEqual([
      `${NOT_ADDED}:three.wav`,
      `${UNSUPPORTED}:two.wav`,
    ]);
  });

  test("a retry from the picker clears only that file's notice", async () => {
    answers({ "/media/one.wav": bad, "/media/two.wav": bad });
    await transcribeFiles(["/media/one.wav", "/media/two.wav"]);
    answers({});
    picked = ["/media/one.wav"];
    expect(await pickAndTranscribeFiles()).toBe(true);
    expect(footer()).toEqual([`${UNSUPPORTED}:two.wav`]);
    expect(toasts()).toEqual(["file:/media/two.wav"]);
  });

  test("a path repeated in one batch is read twice", async () => {
    let count = 0;
    transcribeFile.mockImplementation(async () => (count++ ? ok : bad));
    const path = "/media/one.wav";
    expect(await transcribeFiles([path, path])).toBe(1);
    expect(calls()).toEqual([path, path]);
    expect(pending()).toEqual([]);
    expect(footer()).toEqual([]);
    expect(toasts()).toEqual([]);
  });

  test("the newest retry owns the notice when the same path is dropped twice", async () => {
    const paths = ["/media/repeated.wav"];
    for (const newer of [ok, bad]) {
      let release!: (value: Answer) => void;
      transcribeFile.mockImplementationOnce(
        () =>
          new Promise<Answer>((resolve) => {
            release = resolve;
          }),
      );
      transcribeFile.mockImplementationOnce(async () => newer);
      const older = transcribeFiles(paths);
      await transcribeFiles(paths);
      release(newer === ok ? bad : ok);
      await older;
      expect(footer()).toEqual(
        newer === ok ? [] : [`${UNSUPPORTED}:repeated.wav`],
      );
      expect(pending()).toEqual([]);
    }
  });

  test("simultaneous drops each remove only their own rows", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    transcribeFile.mockImplementation(async (path: string) => {
      if (path === "/media/slow.wav") await gate;
      return ok;
    });
    const slow = transcribeFiles(["/media/slow.wav"]);
    expect(await transcribeFiles(["/media/slow-not.wav"])).toBe(1);
    expect(pending().map((read) => read.name)).toEqual(["slow.wav"]);
    release();
    expect(await slow).toBe(1);
    expect(pending()).toEqual([]);
  });
});
