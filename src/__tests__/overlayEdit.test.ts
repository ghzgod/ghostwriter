import { describe, expect, test } from "bun:test";
import { tailAfter } from "@/overlay/overlayEdit";

describe("tailAfter", () => {
  test("nothing new after the same text", () => {
    expect(tailAfter("the quick brown", "The quick brown.")).toBe("");
  });

  test("new speech after the base", () => {
    expect(tailAfter("the quick brown", "the quick brown fox jumps")).toBe(
      "fox jumps",
    );
  });

  test("a word the later preview revised is not repeated", () => {
    expect(tailAfter("get some content", "get some context and more")).toBe(
      "and more",
    );
  });

  test("an empty base takes the whole preview", () => {
    expect(tailAfter("", "red green blue")).toBe("red green blue");
  });

  test("keeps the casing and punctuation of the tail", () => {
    expect(tailAfter("alpha beta", "Alpha, beta. Gamma, Delta!")).toBe(
      "Gamma, Delta!",
    );
  });

  test("numbers written differently count as one revised word", () => {
    expect(tailAfter("one two", "12")).toBe("");
  });
});
