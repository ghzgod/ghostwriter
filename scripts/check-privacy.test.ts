import { afterAll, describe, expect, test } from "bun:test";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const root = join(import.meta.dir, "..");
const dirs: string[] = [];
afterAll(() => {
  for (const dir of dirs) rmSync(dir, { recursive: true, force: true });
});

// Built at run time, so this file doesn't trip the check it tests.
const address = [10, 20, 30, 40].join(".");
const word = "Zorblatt";

/** A throwaway repo holding the checker, with a home folder of its own. */
function repo() {
  const dir = mkdtempSync(join(tmpdir(), "privacy-"));
  const home = mkdtempSync(join(tmpdir(), "privacy-home-"));
  dirs.push(dir, home);
  for (const file of [
    "scripts/check-privacy.ts",
    "scripts/privacy-allow.txt",
    "scripts/privacy/given-names.txt",
    "scripts/privacy/surnames.txt",
    "src-tauri/src/audio_toolkit/common_english_words.txt",
  ]) {
    mkdirSync(join(dir, dirname(file)), { recursive: true });
    copyFileSync(join(root, file), join(dir, file));
  }
  const author = "Test Author";
  const email = "test@users.noreply.github.com";
  const env = {
    PATH: process.env.PATH ?? "",
    HOME: home,
    // Where Windows looks for the home folder, and what its programs need.
    USERPROFILE: home,
    SystemRoot: process.env.SystemRoot ?? "",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_AUTHOR_NAME: author,
    GIT_AUTHOR_EMAIL: email,
    GIT_COMMITTER_NAME: author,
    GIT_COMMITTER_EMAIL: email,
  };
  const exec = (...cmd: string[]) => Bun.spawnSync(cmd, { cwd: dir, env });
  const git = (...args: string[]) => {
    const r = exec("git", ...args);
    if (r.exitCode !== 0) throw new Error(r.stderr.toString());
  };
  const commit = (file: string, text: string) => {
    writeFileSync(join(dir, file), text);
    git("add", file);
    git("commit", "-q", "-m", `Change ${file}`);
  };
  const check = () => {
    const r = exec(
      process.execPath,
      "scripts/check-privacy.ts",
      "0".repeat(40),
      "HEAD",
    );
    return { code: r.exitCode, out: r.stderr.toString() };
  };
  const tree = (rev: string) =>
    exec(process.execPath, "scripts/check-privacy.ts", "--tree", rev).exitCode;
  git("init", "-q", "-b", "main");
  // The checker's own files are already on the remote.
  git("add", "-A");
  git("commit", "-q", "-m", "Start");
  return { dir, home, git, commit, check, tree };
}

describe("a push with no trusted base", () => {
  test("finds what an earlier commit added and a later one removed", () => {
    const { commit, check } = repo();
    commit("notes.txt", `server ${address}\n`);
    commit("notes.txt", "server\n");
    commit("other.txt", "nothing\n");
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("notes.txt:1");
  });

  test("reads a file whose name git quotes", () => {
    const { commit, check } = repo();
    commit("zorblatt-résumé draft.txt", `server ${address}\n`);
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("zorblatt-résumé draft.txt:1");
  });

  test("reads file names when git is set to leave out prefixes", () => {
    const { git, commit, check } = repo();
    git("config", "diff.noprefix", "true");
    commit("notes.txt", `server ${address}\n`);
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("notes.txt:1");
  });

  test("reads the file after a lock file when git joins hunks", () => {
    const { dir, git, commit, check } = repo();
    git("config", "diff.interHunkContext", "1");
    commit("packages.lock", "one\ntwo\nthree\n");
    writeFileSync(join(dir, "packages.lock"), "uno\ntwo\ntres\n");
    git("add", "packages.lock");
    commit("server.txt", `server ${address}\n`);
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("server.txt:1");
  });

  test("takes an added line that looks like a header as text", () => {
    const { commit, check } = repo();
    commit("notes.txt", `++ a heading\nserver ${address}\n`);
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("notes.txt:2");
  });

  test("does not count an earlier commit's dictionary word as known", () => {
    const { home, commit, check } = repo();
    const settings = join(home, ".local/share/app.ghostwriter.desktop");
    mkdirSync(settings, { recursive: true });
    writeFileSync(
      join(settings, "settings_store.json"),
      JSON.stringify({ settings: { custom_words: [word] } }),
    );
    commit("notes.txt", `${word}\n`);
    commit("other.txt", "nothing\n");
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("notes.txt:1");
  });

  const picture = new Uint8Array([137, 80, 0, 1]);

  // What each name gives away, and the name around it. A picture's contents
  // aren't read, but its name is.
  const secrets = {
    "a private IP address": address,
    "email address": ["zorblatt", "quillmont.org"].join("@"),
    "phone number": ["212", "867", "4410"].join("-"),
  };
  const names = (
    [
      ["host_", "_front.png", "a private IP address"],
      ["host.", ".front.png", "a private IP address"],
      ["host2.", ".png", "a private IP address"],
      ["host.2.", ".png", "a private IP address"],
      ["host.999.", ".png", "a private IP address"],
      ["backup.001.", ".txt", "a private IP address"],
      ["log.20200102.", ".txt", "a private IP address"],
      ["", ".png", "a private IP address"],
      ["", ".png", "email address"],
      ["", ".test.ts", "email address"],
      ["", ".png", "phone number"],
      ["", ".test.ts", "phone number"],
    ] as const
  ).map(([before, after, kind]) => ({ before, after, kind }));

  test.each(names)(
    "reads file name $before…$after for $kind, and never prints it",
    ({ before, after, kind }) => {
      const { dir, git, check } = repo();
      const name = `${before}${secrets[kind]}${after}`;
      writeFileSync(join(dir, name), picture);
      git("add", name);
      git("commit", "-q", "-m", "Add a file");
      const result = check();
      expect(result.code).toBe(1);
      expect(result.out).toContain(`(hidden)  ${kind}`);
      expect(result.out).not.toContain(secrets[kind]);
    },
  );

  test.each(names)(
    "reads file name $before…$after for $kind after a later commit removed it",
    ({ before, after, kind }) => {
      const { dir, git, check } = repo();
      const name = `${before}${secrets[kind]}${after}`;
      writeFileSync(join(dir, name), picture);
      git("add", name);
      git("commit", "-q", "-m", "Add a file");
      git("rm", "-q", name);
      git("commit", "-q", "-m", "Drop it");
      const result = check();
      expect(result.code).toBe(1);
      expect(result.out).toContain(`(hidden)  ${kind}`);
    },
  );

  test("passes the same names with nothing to give away in them", () => {
    const { dir, git, check } = repo();
    for (const { before, after } of names)
      writeFileSync(join(dir, `${before}front${after}`), picture);
    git("add", ".");
    git("commit", "-q", "-m", "Add files");
    const result = check();
    expect(result.out).not.toContain("(hidden)");
    expect(result.code).toBe(0);
  });

  test("hides the whole path when what it gives away spans its parts", () => {
    const { dir, git, commit, check } = repo();
    commit("notes.txt", "nothing\n");
    const home = ["docs", "Users", "zorblatt"].join("/");
    mkdirSync(join(dir, home), { recursive: true });
    writeFileSync(join(dir, home, `${address}.png`), "");
    git("add", ".");
    git("commit", "-q", "-m", "Add a file");
    const result = check();
    expect(result.code).toBe(1);
    expect(result.out).toContain("(hidden)  a private IP address");
    expect(result.out).not.toContain("zorblatt");
    expect(result.out).not.toContain(address);
  });

  test("trusts what origin/main already holds", () => {
    const { git, commit, check } = repo();
    commit("notes.txt", `server ${address}\n`);
    git("update-ref", "refs/remotes/origin/main", "HEAD");
    commit("other.txt", "nothing\n");
    expect(check().code).toBe(0);
  });
});

test("a tree that can't be read is not reported as clean", () => {
  const { tree } = repo();
  expect(tree("HEAD")).toBe(0);
  expect(tree("no-such-revision")).not.toBe(0);
});
