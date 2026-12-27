import { afterAll, describe, expect, test } from "bun:test";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = mkdtempSync(join(tmpdir(), "attach-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

const VERSION = "9.9.9";
const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const keyId = Buffer.from("testkey1");
const base64 = (text: string) => Buffer.from(text).toString("base64");

/** A minisign signature of `data`, as the .sig files hold it. */
const signatureOf = (data: Buffer) => {
  const digest = createHash("blake2b512").update(data).digest();
  const signed = sign(null, digest, privateKey);
  const global = sign(
    null,
    Buffer.concat([signed, Buffer.from("test")]),
    privateKey,
  );
  const line = Buffer.concat([Buffer.from("ED"), keyId, signed]);
  return base64(
    `untrusted comment: test\n${line.toString("base64")}\n` +
      `trusted comment: test\n${global.toString("base64")}\n`,
  );
};

const names = [
  "Ghostwriter.app.tar.gz",
  ...[
    "amd64.AppImage",
    "aarch64.AppImage",
    "amd64.deb",
    "arm64.deb",
    "x64-setup.exe",
    "arm64-setup.exe",
    "x64_en-US.msi",
    "arm64_en-US.msi",
  ].map((name) => `Ghostwriter_${VERSION}_${name}`),
  `Ghostwriter-${VERSION}-1.x86_64.rpm`,
  `Ghostwriter-${VERSION}-1.aarch64.rpm`,
];

/**
 * Runs the script against a stand-in `gh` whose release answers `state`, and
 * reads as published once `publishAfter` changes were made.
 */
const attach = (
  state: string,
  { broken = false, publishAfter = 1000 } = {},
) => {
  const dir = mkdtempSync(join(root, "run-"));
  for (const sub of ["scripts/ci", "src-tauri", "built", "bin"])
    mkdirSync(join(dir, sub), { recursive: true });
  for (const name of ["attach-release.sh", "mac-jobs.sh", "verify-update.mjs"])
    copyFileSync(join(import.meta.dir, name), join(dir, "scripts/ci", name));
  const der = publicKey.export({ format: "der", type: "spki" });
  const key = Buffer.concat([Buffer.from("Ed"), keyId, der.subarray(-32)]);
  const pubkey = base64(`untrusted comment: test\n${key.toString("base64")}\n`);
  writeFileSync(
    join(dir, "src-tauri/tauri.conf.json"),
    JSON.stringify({ plugins: { updater: { pubkey } } }),
  );
  for (const name of names) {
    const data = Buffer.from(name);
    writeFileSync(join(dir, "built", name), data);
    writeFileSync(join(dir, "built", `${name}.sig`), signatureOf(data));
  }
  if (broken)
    writeFileSync(
      join(dir, "built", `Ghostwriter_${VERSION}_amd64.deb`),
      "changed after signing",
    );
  writeFileSync(
    join(dir, "built", `Ghostwriter_${VERSION}_universal.dmg`),
    "d",
  );
  const gh = join(dir, "bin/gh");
  writeFileSync(
    gh,
    `#!/usr/bin/env bash
case "$*" in
  *"/jobs?"*) echo '{"jobs":[]}' ;;
  *"-X "*) echo "$*" >>"${dir}/changes" ;;
  *"/assets?"*) printf '1\\tGhostwriter_${VERSION}_universal.dmg\\n2\\tGhostwriter_universal.app.tar.gz\\n' ;;
  *".draft"*)
    if [ -f "${dir}/changes" ] && [ "$(wc -l <"${dir}/changes")" -ge ${publishAfter} ]; then
      echo "false v${VERSION}"
    else
      echo "${state}"
    fi ;;
esac
`,
  );
  chmodSync(gh, 0o755);
  const run = Bun.spawnSync(
    ["bash", join(dir, "scripts/ci/attach-release.sh"), join(dir, "built")],
    {
      env: {
        ...process.env,
        PATH: `${join(dir, "bin")}:${process.env.PATH}`,
        REPO: "owner/repo",
        RELEASE_ID: "1",
        VERSION,
        GITHUB_RUN_ID: "2",
        GITHUB_REPOSITORY: "owner/repo",
      },
    },
  );
  const changes = join(dir, "changes");
  return {
    code: run.exitCode,
    output: run.stdout.toString() + run.stderr.toString(),
    changes: existsSync(changes) ? readFileSync(changes, "utf8") : "",
  };
};

// The script is for bash on the Linux runner that publishes.
describe.skipIf(process.platform === "win32")("attach-release.sh", () => {
  test("signed packages go to the draft of this version", () => {
    const run = attach(`true v${VERSION}`);
    expect(run.output).toContain("Attached latest.json");
    expect(run.code).toBe(0);
  });

  test("a package that doesn't fit its signature stops every upload", () => {
    const run = attach(`true v${VERSION}`, { broken: true });
    expect(run.output).toContain("the signature doesn't fit the file");
    expect(run.code).not.toBe(0);
    expect(run.changes).toBe("");
  });

  test.each([`false v${VERSION}`, "true v1.0.0"])(
    "a release that answers %s is left alone",
    (state) => {
      const run = attach(state);
      expect(run.output).toContain("so it is left as it is");
      expect(run.code).not.toBe(0);
      expect(run.changes).toBe("");
    },
  );

  // After an upload, before an old file's delete, and before the notes edit: 2
  // deletes and 24 uploads come first.
  test.each([1, 2, 26])(
    "a release published after %d changes gets no more",
    (publishAfter) => {
      const run = attach(`true v${VERSION}`, { publishAfter });
      expect(run.output).toContain("so it is left as it is");
      expect(run.code).not.toBe(0);
      expect(run.changes.trim().split("\n")).toHaveLength(publishAfter);
    },
  );
});
