import { describe, expect, test } from "bun:test";
import { buildIssueUrl, MAX_URL_LENGTH, REPO_URL } from "@/lib/bugReport";

const DIAG = (lines: number) =>
  `App version: 2.0.0\nOS: macos 14\n\nRecent warnings and errors (${lines} of at most 40):\n` +
  Array.from(
    { length: lines },
    (_, i) => `[ts][x][WARN] line ${i} ${"y".repeat(200)}`,
  ).join("\n");

describe("buildIssueUrl", () => {
  test("targets the repo's bug_report template with title and body", () => {
    const url = new URL(
      buildIssueUrl({
        title: "A b",
        description: "it broke",
        diagnostics: null,
      }),
    );
    expect(`${url.origin}${url.pathname}`).toBe(`${REPO_URL}/issues/new`);
    expect(url.searchParams.get("template")).toBe("bug_report.yml");
    expect(url.searchParams.get("title")).toBe("A b");
    expect(url.searchParams.get("body")).toContain(
      "## What happened\n\nit broke",
    );
  });

  test("leaves diagnostics out unless given", () => {
    const url = buildIssueUrl({
      title: "t",
      description: "d",
      diagnostics: null,
    });
    expect(url).not.toContain("Diagnostics");
    expect(url).not.toContain("diagnostics=");
  });

  test("puts diagnostics in a fenced block when given", () => {
    const url = new URL(
      buildIssueUrl({
        title: "t",
        description: "d",
        diagnostics: "App version: 2",
      }),
    );
    expect(url.searchParams.get("body")).toContain(
      "## Diagnostics\n\n```\nApp version: 2\n```",
    );
    expect(url.searchParams.get("diagnostics")).toBe("App version: 2");
  });

  test("trims the log section first to stay under the limit", () => {
    const url = buildIssueUrl({
      title: "t",
      description: "d".repeat(500),
      diagnostics: DIAG(40),
    });
    expect(url.length).toBeLessThanOrEqual(MAX_URL_LENGTH);
    const body = new URL(url).searchParams.get("body") ?? "";
    expect(body).toContain("App version: 2.0.0");
    expect(body).toContain("d".repeat(500));
  });
});
