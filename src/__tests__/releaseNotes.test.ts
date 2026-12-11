import { describe, expect, test } from "bun:test";
import { compareVersions } from "../components/whats-new/versionOrder";

describe("compareVersions", () => {
  test("numeric prerelease parts compare as numbers", () => {
    expect(compareVersions("2.0.0-beta.2", "2.0.0-beta.10")).toBeLessThan(0);
    expect(compareVersions("2.0.0-beta.10", "2.0.0-beta.2")).toBeGreaterThan(0);
  });

  test("a release is newer than its prereleases", () => {
    expect(compareVersions("2.0.0-beta.10", "2.0.0")).toBeLessThan(0);
    expect(compareVersions("2.0.0", "2.0.0-beta.1")).toBeGreaterThan(0);
  });

  test("core numbers come first", () => {
    expect(compareVersions("1.9.9", "2.0.0-beta.1")).toBeLessThan(0);
    expect(compareVersions("v2.0.1", "2.0.0")).toBeGreaterThan(0);
  });

  test("equal and unparseable versions compare equal", () => {
    expect(compareVersions("2.0.0-beta.7", "2.0.0-beta.7")).toBe(0);
    expect(compareVersions("nope", "2.0.0")).toBe(0);
  });

  test("a shorter prerelease sorts first; numbers before words", () => {
    expect(compareVersions("2.0.0-beta", "2.0.0-beta.1")).toBeLessThan(0);
    expect(compareVersions("2.0.0-1", "2.0.0-alpha")).toBeLessThan(0);
    expect(compareVersions("2.0.0-alpha", "2.0.0-beta")).toBeLessThan(0);
  });
});
