/**
 * Keeps personal details off GitHub. Scans what a push adds (each added
 * line, each commit message, each commit's author and committer) and fails
 * on:
 *
 * - a private term: a name, handle or path that identifies the people who
 *   build Ghostwriter. The list never lives in the repo. It comes from the
 *   PRIVACY_TERMS secret in CI and from ~/.config/ghostwriter/private-terms.txt
 *   on a developer's machine, one term per line.
 * - an email address, phone number or @handle that isn't on
 *   scripts/privacy-allow.txt, the list of made-up ones the tests use.
 * - a commit signed with an address other than a GitHub noreply one.
 *
 * Nothing it finds is printed, only where it is, because CI logs are public.
 *
 * Run: bun scripts/check-privacy.ts <base> <head>  (what head adds over base)
 *      bun scripts/check-privacy.ts --tree [rev]   (every line in a tree)
 * The pre-push hook (.githooks/pre-push) and .github/workflows/privacy.yml
 * run it on every push.
 */
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = join(import.meta.dir, "..");
const NO_COMMIT = /^0+$/;

const git = (...args: string[]): string => {
  const r = spawnSync("git", args, {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 1 << 30,
  });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout;
};
const isCommit = (rev: string) =>
  !NO_COMMIT.test(rev) &&
  spawnSync("git", ["cat-file", "-e", `${rev}^{commit}`], { cwd: ROOT })
    .status === 0;

// ---- What counts as private -------------------------------------------------

const terms = [
  ...(process.env.PRIVACY_TERMS ?? "").split(/[\n,]/),
  ...(() => {
    const file = join(homedir(), ".config/ghostwriter/private-terms.txt");
    return existsSync(file) ? readFileSync(file, "utf8").split("\n") : [];
  })(),
]
  .map((t) => t.trim().toLowerCase())
  .filter((t) => t && !t.startsWith("#"));

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** A term matches as a whole word, or anywhere if it holds a / or @. */
const termPatterns = terms.map((t) =>
  /[/@]/.test(t)
    ? new RegExp(escape(t), "i")
    : new RegExp(`(?<![\\p{L}\\p{N}])${escape(t)}(?![\\p{L}\\p{N}])`, "iu"),
);

const allow = {
  exact: new Set<string>(),
  domains: [] as string[],
  paths: [] as string[],
};
for (const raw of readFileSync(
  join(ROOT, "scripts/privacy-allow.txt"),
  "utf8",
).split("\n")) {
  const line = raw.trim();
  if (!line || line.startsWith("#")) continue;
  if (line.startsWith("domain:"))
    allow.domains.push(line.slice(7).toLowerCase());
  else if (line.startsWith("path:")) allow.paths.push(line.slice(5));
  else allow.exact.add(line.toLowerCase());
}
const allowedDomain = (domain: string) =>
  allow.domains.some((d) => domain === d || domain.endsWith(`.${d}`));

const EMAIL =
  /[A-Za-z0-9._%+-]+@([A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,})/g;
/**
 * A North American number: 212-555-0147, (212) 555 0147, +1 212.555.0147.
 * Area code and exchange start 2-9, as every real one does.
 */
const PHONE =
  /(?<![\w.])(?:\+?1[\s.-])?\(?([2-9]\d{2})\)?[\s.-]([2-9]\d{2})[\s.-](\d{4})(?![\w.])/g;
/** An international number written +CC then at least seven more digits. */
const INTL_PHONE = /(?<![\w.])\+\d{1,3}(?:[\s.-]?\d){7,12}(?![\w.])/g;
/**
 * @name not inside an email, a package scope (@scope/pkg), a placeholder
 * (@NAME@) or an attribute test (@class,).
 */
const HANDLE =
  /(?<![\w.@/\\(-])@([A-Za-z_][A-Za-z0-9_.]{1,38}[A-Za-z0-9_])(?![\w/@-])/g;
/** What follows an @ in a file name (icon@2x.png), not a mail domain. */
const FILE_EXT = /\.(png|jpe?g|gif|svg|webp|ico|icns|json|js|ts|css|html)$/i;
/** Words that follow an @ in code and docs, not people. */
const AT_WORDS = new Set(
  (
    "media apply import tailwind layer keyframes font-face supports container " +
    "property tauri param returns return throws type typedef deprecated see " +
    "example link default override ts-expect-error ts-ignore ts-nocheck " +
    "jsx jsxImportSource license author since todo fixme note internal " +
    "inheritdoc template property readonly private public protected " +
    "dataclass property staticmethod classmethod pytest mock patch " +
    "github actions dependabot types vitejs babel eslint testing-library " +
    "playwright radix-ui tanstack microsoft vue charset namespace page " +
    "font-feature-values counter-style document viewport main latest theme " +
    "generated available args key class yes no objc selector protocol end " +
    "interface implementation synthesize dynamic autoreleasepool handle " +
    "handles name"
  ).split(/\s+/),
);

type Finding = { where: string; kind: string };

/** What on one line gives someone away. Values are never returned. */
function scanLine(line: string): string[] {
  const kinds: string[] = [];
  for (const re of termPatterns) if (re.test(line)) kinds.push("private term");
  for (const m of line.matchAll(EMAIL)) {
    const addr = m[0].toLowerCase();
    const domain = m[1].toLowerCase();
    if (allow.exact.has(addr) || allowedDomain(domain) || FILE_EXT.test(domain))
      continue;
    kinds.push("email address");
  }
  const phones = [...line.matchAll(PHONE)].filter(
    // 555 numbers are set aside for fiction.
    (m) => m[1] !== "555" && m[2] !== "555" && !allow.exact.has(m[0].trim()),
  );
  const intl = [...line.matchAll(INTL_PHONE)].filter(
    (m) => !allow.exact.has(m[0].trim()),
  );
  if (phones.length || intl.length) kinds.push("phone number");
  for (const m of line.matchAll(HANDLE)) {
    const word = m[1].toLowerCase();
    if (
      AT_WORDS.has(word) ||
      allow.exact.has(`@${word}`) ||
      allowedDomain(word)
    )
      continue;
    kinds.push("@handle");
  }
  return kinds;
}

const skipPath = (path: string) => allow.paths.some((p) => path.startsWith(p));

/** Added lines of base..head, with their file and line number. */
function scanDiff(base: string, head: string, out: Finding[]) {
  const diff = git(
    "diff",
    "--no-color",
    "--no-ext-diff",
    "-U0",
    "--no-renames",
    base,
    head,
  );
  let file = "";
  let lineNo = 0;
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++ ")) {
      file = line.startsWith("+++ b/") ? line.slice(6) : "";
      continue;
    }
    const hunk = line.match(/^@@ -\S+ \+(\d+)/);
    if (hunk) {
      lineNo = Number(hunk[1]);
      continue;
    }
    if (!line.startsWith("+") || !file || skipPath(file)) continue;
    for (const kind of scanLine(line.slice(1)))
      out.push({ where: `${file}:${lineNo}`, kind });
    lineNo++;
  }
}

/** Every line of every text file in a tree. */
function scanTree(rev: string, out: Finding[]) {
  const grep = spawnSync("git", ["grep", "-I", "-n", "-e", "", rev], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 1 << 30,
  }).stdout;
  for (const line of grep.split("\n")) {
    const m = line.match(/^[^:]+:([^:]+):(\d+):(.*)$/);
    if (!m || skipPath(m[1])) continue;
    for (const kind of scanLine(m[3]))
      out.push({ where: `${m[1]}:${m[2]}`, kind });
  }
}

/** Commit messages and identities of the commits in base..head. */
function scanCommits(range: string[], out: Finding[]) {
  const SEP = "\u001e";
  const log = git(
    "log",
    "--format=%H%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B" + SEP,
    ...range,
  );
  for (const entry of log.split(SEP)) {
    const [sha, an, ae, cn, ce, body] = entry.trim().split("\u001f");
    if (!sha) continue;
    const where = `commit ${sha.slice(0, 7)}`;
    for (const email of [ae, ce]) {
      const e = email.toLowerCase();
      if (
        !e.endsWith("@users.noreply.github.com") &&
        e !== "noreply@github.com"
      )
        out.push({
          where,
          kind: "commit email that isn't a GitHub noreply address",
        });
    }
    for (const name of [an, cn])
      for (const kind of scanLine(name))
        out.push({ where, kind: `${kind} in the author name` });
    for (const kind of scanLine(body ?? ""))
      out.push({ where, kind: `${kind} in the message` });
  }
}

const findings: Finding[] = [];
const args = process.argv.slice(2);
if (args[0] === "--tree") {
  scanTree(args[1] ?? "HEAD", findings);
} else {
  const head = args[1] ?? "HEAD";
  let base = args[0];
  // A new branch, or a force push whose old tip isn't here: scan what head
  // adds over main, or failing that over its parent.
  if (!base || !isCommit(base)) {
    const main = ["origin/main", "main"].find(isCommit);
    const fork = main
      ? spawnSync("git", ["merge-base", head, main], {
          cwd: ROOT,
          encoding: "utf8",
        }).stdout.trim()
      : "";
    const headSha = git("rev-parse", head).trim();
    base =
      fork && fork !== headSha ? fork : isCommit(`${head}^`) ? `${head}^` : "";
  }
  if (base) {
    scanDiff(base, head, findings);
    scanCommits([`${base}..${head}`], findings);
  } else {
    scanTree(head, findings);
    scanCommits([head], findings);
  }
}

if (!terms.length)
  console.warn(
    "No private terms loaded: set PRIVACY_TERMS or write ~/.config/ghostwriter/private-terms.txt.",
  );
if (findings.length) {
  console.error(
    `Personal details found (${findings.length}). Values are hidden; open each place to see it.`,
  );
  for (const f of findings) console.error(`  ${f.where}  ${f.kind}`);
  console.error(
    "Take them out, or if one is made up for a test, add it to scripts/privacy-allow.txt.",
  );
  process.exit(1);
}
console.log(`No personal details (${terms.length} private terms checked).`);
