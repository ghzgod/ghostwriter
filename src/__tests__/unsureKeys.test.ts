import { describe, expect, test } from "bun:test";
import { handleKey, type KeyContext } from "../unsure/keys";

const ctx = (over: Partial<KeyContext> = {}): KeyContext => ({
  guessCount: 3,
  highlighted: 0,
  typed: "",
  canReplay: true,
  ...over,
});

describe("digits", () => {
  test("pick the matching guess while the input is empty", () => {
    const r = handleKey(ctx(), { key: "2" });
    expect(r.effect).toEqual({ kind: "guess", index: 1 });
    expect(r.preventDefault).toBe(true);
  });
  test("are typed as text once the input has something", () => {
    const r = handleKey(ctx({ typed: "a" }), { key: "2" });
    expect(r.effect).toBeNull();
    expect(r.preventDefault).toBe(false);
  });
  test("past the last guess are left to the input", () => {
    const r = handleKey(ctx({ guessCount: 2 }), { key: "3" });
    expect(r.effect).toBeNull();
    expect(r.preventDefault).toBe(false);
  });
});

describe("arrows", () => {
  test("move the highlight and stop at the ends", () => {
    expect(handleKey(ctx(), { key: "ArrowDown" }).highlighted).toBe(1);
    expect(
      handleKey(ctx({ highlighted: 2 }), { key: "ArrowDown" }).highlighted,
    ).toBe(2);
    expect(
      handleKey(ctx({ highlighted: 1 }), { key: "ArrowUp" }).highlighted,
    ).toBe(0);
    expect(handleKey(ctx(), { key: "ArrowUp" }).highlighted).toBe(0);
  });
  test("do nothing with no guesses", () => {
    const r = handleKey(ctx({ guessCount: 0 }), { key: "ArrowDown" });
    expect(r.highlighted).toBe(0);
  });
});

describe("return", () => {
  test("uses the typed text when there is some", () => {
    const r = handleKey(ctx({ typed: "  Siobhan " }), { key: "Enter" });
    expect(r.effect).toEqual({ kind: "typed", text: "Siobhan" });
  });
  test("uses the highlighted guess when the input is empty", () => {
    const r = handleKey(ctx({ highlighted: 2 }), { key: "Enter" });
    expect(r.effect).toEqual({ kind: "guess", index: 2 });
  });
  test("keeps what was heard with no guesses and no text", () => {
    const r = handleKey(ctx({ guessCount: 0 }), { key: "Enter" });
    expect(r.effect).toEqual({ kind: "keep" });
    expect(r.preventDefault).toBe(true);
  });
  test("keeps what was heard when only spaces are typed and no guesses", () => {
    const r = handleKey(ctx({ guessCount: 0, typed: "   " }), {
      key: "Enter",
    });
    expect(r.effect).toEqual({ kind: "keep" });
  });
  test("still uses the typed text with no guesses", () => {
    const r = handleKey(ctx({ guessCount: 0, typed: "Siobhan" }), {
      key: "Enter",
    });
    expect(r.effect).toEqual({ kind: "typed", text: "Siobhan" });
  });
  test("an input method mid-composition keeps its Return", () => {
    const r = handleKey(ctx({ guessCount: 0 }), {
      key: "Enter",
      isComposing: true,
    });
    expect(r.effect).toBeNull();
  });
});

describe("space", () => {
  test("replays while the input is empty and audio exists", () => {
    expect(handleKey(ctx(), { key: " " }).effect).toEqual({ kind: "replay" });
  });
  test("does nothing without audio, and never types a leading space", () => {
    const r = handleKey(ctx({ canReplay: false }), { key: " " });
    expect(r.effect).toBeNull();
    expect(r.preventDefault).toBe(true);
  });
  test("is a normal character once text is typed", () => {
    const r = handleKey(ctx({ typed: "ab" }), { key: " " });
    expect(r.effect).toBeNull();
    expect(r.preventDefault).toBe(false);
  });
});

describe("escape and modifiers", () => {
  test("escape keeps what was heard", () => {
    expect(handleKey(ctx({ typed: "x" }), { key: "Escape" }).effect).toEqual({
      kind: "keep",
    });
  });
  test("keys during IME composition and with modifiers are ignored", () => {
    expect(
      handleKey(ctx(), { key: "Enter", isComposing: true }).effect,
    ).toBeNull();
    expect(handleKey(ctx(), { key: "1", metaKey: true }).effect).toBeNull();
  });
});
