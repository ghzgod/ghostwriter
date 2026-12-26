import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const script = join(import.meta.dir, "../../scripts/ci/mac-jobs.sh");
const dir = mkdtempSync(join(tmpdir(), "mac-jobs-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

interface Job {
  id: number;
  name: string;
  run_attempt: number;
  status: string;
  conclusion: string | null;
  runner_name: string;
  steps: { conclusion: string }[];
}

const passed = (id: number, name: string, run_attempt = 1): Job => ({
  id,
  name,
  run_attempt,
  status: "completed",
  conclusion: "success",
  runner_name: "Runner 1",
  steps: [{ conclusion: "success" }, { conclusion: "skipped" }],
});
const noMac = (id: number, name: string, run_attempt = 1): Job => ({
  ...passed(id, name, run_attempt),
  conclusion: "cancelled",
  runner_name: "",
  steps: [],
});
const failed = (id: number, name: string, run_attempt = 1): Job => ({
  ...passed(id, name, run_attempt),
  conclusion: "failure",
  steps: [{ conclusion: "failure" }],
});

const run = (mode: string, jobs: Job[], ...platforms: string[]) => {
  const file = join(dir, "jobs.json");
  writeFileSync(file, JSON.stringify({ jobs }));
  const result = Bun.spawnSync(["bash", script, mode, file, ...platforms]);
  return { code: result.exitCode, out: result.stdout.toString().trim() };
};

const M15 = "tests (macos-15)";
const M26 = "tests (macos-26)";
const both = ["macos-15", "macos-26"];

// The script runs on GitHub's Linux machines only.
describe.skipIf(process.platform === "win32")("Mac jobs", () => {
  test("every Mac passed", () => {
    const jobs = [passed(11, M15), passed(12, M26)];
    expect(run("check", jobs, ...both).code).toBe(0);
    expect(run("retry", jobs).out).toBe("");
  });

  test("a platform with no job fails", () => {
    expect(run("check", [], ...both).code).toBe(1);
    expect(run("check", [passed(11, M15)], ...both).code).toBe(1);
  });

  test("a renamed job or a similar name is not taken for the platform", () => {
    expect(run("check", [passed(11, "macos 26 tests")], "macos-26").code).toBe(
      1,
    );
    expect(
      run("check", [passed(11, "tests (macos-15-intel)")], "macos-15").code,
    ).toBe(1);
  });

  test("a build's name also holds its arguments", () => {
    const name =
      "publish-tauri (macos-26, --target universal-apple-darwin) / build";
    expect(run("check", [passed(11, name)], "macos-26").code).toBe(0);
  });

  test("two Macs that never started are run again in turn", () => {
    const first = [noMac(11, M15), noMac(12, M26)];
    expect(run("check", first, ...both).code).toBe(0);
    expect(run("retry", first).out).toBe("11");

    const second = [...first, passed(21, M15, 2)];
    const result = run("check", second, ...both);
    expect(result.code).toBe(0);
    expect(result.out).toContain(`runs again by itself: ${M26}`);
    expect(run("retry", second).out).toBe("12");

    const third = [...second, passed(32, M26, 3)];
    expect(run("check", third, ...both).code).toBe(0);
    expect(run("retry", third).out).toBe("");
  });

  test("an earlier pass does not hide a later failure", () => {
    const jobs = [passed(11, M26), failed(21, M26, 2)];
    expect(run("check", jobs, "macos-26").code).toBe(1);
  });

  test("a failed step inside a success is a failure", () => {
    const jobs = [
      { ...passed(11, M26), steps: [{ conclusion: "failure" }] },
      noMac(12, M15),
    ];
    expect(run("check", jobs, "macos-26").code).toBe(1);
    expect(run("retry", jobs).out).toBe("");
  });

  test("a job canceled after it started, or not finished, has not passed", () => {
    const canceled = { ...passed(11, M26), conclusion: "cancelled" };
    const running = { ...passed(11, M26), status: "queued", conclusion: null };
    expect(run("check", [canceled], "macos-26").code).toBe(1);
    expect(run("check", [running], "macos-26").code).toBe(1);
  });

  test("tries are counted for each Mac, and the fifth is the last", () => {
    const four = [1, 2, 3, 4].map((n) => noMac(n, M26, n));
    expect(run("check", four, "macos-26").code).toBe(0);
    expect(run("retry", four).out).toBe("4");

    const five = [...four, noMac(5, M26, 5)];
    expect(run("check", five, "macos-26").code).toBe(1);
    expect(run("retry", five).out).toBe("");
    // The other Mac still has its own tries left.
    expect(run("retry", [...five, noMac(6, M15, 5)]).out).toBe("6");
  });
});
