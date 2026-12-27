/**
 * Keeps personal details off GitHub. Scans what a push adds (each added
 * line, each commit message, each commit's author and committer) and fails
 * on a kind of detail, never on a stored list of anyone's details:
 *
 * - the person pushing: their account name, full name, home folder and
 *   computer name, and the words in their own Ghostwriter dictionary, all
 *   read from this machine as the check runs. (CI adds whatever the
 *   PRIVACY_TERMS secret holds.)
 * - a person's name: a first name followed by a surname (scripts/privacy/,
 *   public US records), or one written as an address ("first dot last at").
 * - contact details: an email address, written or spoken ("x at example dot com"),
 *   a phone number or an @handle, unless scripts/privacy-allow.txt lists it
 *   as made up.
 * - private infrastructure: a home folder path, a private or VPN-range IP
 *   address, a MAC address, a local host name, or a home-server platform.
 * - an AI assistant credited or named (a co-author line, "generated with").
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
import { homedir, hostname, userInfo } from "node:os";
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

const run = (cmd: string, ...args: string[]) =>
  spawnSync(cmd, args, { encoding: "utf8" }).stdout?.trim() ?? "";
const words = (path: string) =>
  new Set(
    readFileSync(join(ROOT, path), "utf8")
      .split("\n")
      .map((w) => w.trim().toLowerCase())
      .filter((w) => w && !w.startsWith("#")),
  );
const COMMON = words("src-tauri/src/audio_toolkit/common_english_words.txt");
const GIVEN = words("scripts/privacy/given-names.txt");
const SURNAMES = words("scripts/privacy/surnames.txt");

/** Who is pushing, as this machine knows them. */
function identity(): string[] {
  const out: string[] = [userInfo().username, homedir()];
  out.push(...run("id", "-F").split(/\s+/)); // the macOS full name
  out.push(run("scutil", "--get", "ComputerName"));
  out.push(hostname().replace(/\.local$/, ""));
  // A noreply email means the git name is the public GitHub login.
  const email = run("git", "config", "--global", "user.email");
  if (email && !email.endsWith("@users.noreply.github.com"))
    out.push(email, run("git", "config", "--global", "user.name"));
  return out.filter((t) => t.length >= 3 && !COMMON.has(t.toLowerCase()));
}

/**
 * The words in this machine's own Ghostwriter dictionary. They are someone's
 * names, projects and servers, so a test or example never borrows one.
 */
function dictionaryWords(): string[] {
  const dirs = [
    "Library/Application Support/app.ghostwriter.desktop",
    ".local/share/app.ghostwriter.desktop",
    "AppData/Roaming/app.ghostwriter.desktop",
  ];
  const out: unknown[] = [];
  for (const dir of dirs) {
    const file = join(homedir(), dir, "settings_store.json");
    if (!existsSync(file)) continue;
    try {
      const raw = JSON.parse(readFileSync(file, "utf8"));
      const s = raw.settings ?? raw;
      out.push(...(s.custom_words ?? []));
      for (const a of s.word_aliases ?? [])
        out.push(a.word, ...(a.heard ?? []), ...(a.only_with ?? []));
      for (const p of s.spoken_patterns ?? []) out.push(...(p.only_when ?? []));
    } catch {
      // A settings file caught mid-write is skipped.
    }
  }
  // An everyday word ("wanted") says nothing about anyone.
  return out.filter(
    (t): t is string =>
      typeof t === "string" &&
      t.trim().length >= 3 &&
      !t
        .toLowerCase()
        .split(/[\s.-]+/)
        .every((w) => COMMON.has(w)),
  );
}

const terms = [
  ...(process.env.PRIVACY_TERMS ?? "").split(/[\n,]/),
  ...identity(),
]
  .map((t) => t.trim().toLowerCase())
  .filter((t) => t && !t.startsWith("#"));
const dictTerms = [
  ...new Set(dictionaryWords().map((t) => t.trim().toLowerCase())),
];

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
/** A term matches as a whole word, or anywhere if it holds a / or @. */
const termRe = (t: string) =>
  /[/@]/.test(t)
    ? new RegExp(escape(t), "i")
    : new RegExp(`(?<![\\p{L}\\p{N}])${escape(t)}(?![\\p{L}\\p{N}])`, "iu");
const termPatterns = terms.map(termRe);
/** A dictionary word the repo already held at the base is its own word. */
let dictPatterns: RegExp[] = [];
function loadDictionary(base: string | null) {
  let known = new Set<string>();
  if (base && dictTerms.length) {
    const r = spawnSync(
      "git",
      [
        "grep",
        "-I",
        "-h",
        "-o",
        "-i",
        "-w",
        "-F",
        ...dictTerms.flatMap((t) => ["-e", t]),
        base,
      ],
      { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 30 },
    );
    known = new Set((r.stdout ?? "").split("\n").map((t) => t.toLowerCase()));
  }
  dictPatterns = dictTerms.filter((t) => !known.has(t)).map(termRe);
}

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

/** First name then surname: "Fern Quill", "Fern.Quill". */
const PERSON =
  /(?<!\p{L})(\p{Lu}\p{Ll}+)(?:\s+|[._])(\p{Lu}\p{Ll}+)(?!\p{L})/gu;
/** The name lists are English; other locales' prose reads as names to them. */
const foreignLocale = (file: string) =>
  file.startsWith("src/i18n/locales/") &&
  !file.startsWith("src/i18n/locales/en/");
/** A name written as an address: "fern.quill@", "fern dot quill at". */
const NAME_ADDRESS =
  /\b([a-z]+)(?:\.|_|-| dot | underscore | dash )([a-z]+)(?=@((?:[a-z0-9-]+\.)+[a-z]{2,})\b| at ([a-z0-9]+(?:(?:\.| dot )[a-z0-9]+)+))/gi;
/** An address said aloud: "fern at inkwell dot io". */
const SPOKEN_EMAIL =
  /\b([a-z0-9]+(?:(?:[._-]| (?:dot|underscore|dash|hyphen) )[a-z0-9]+)*) at ([a-z0-9]+(?:(?:\.| dot )[a-z0-9]+)+)\b/gi;
const HOME_PATH =
  /(?:\/Users\/|\/home\/|[A-Za-z]:\\\\?Users\\\\?)([A-Za-z0-9._-]+)/g;
// After a dot it can be part of a file name ("host.<address>.png"), but not
// after a short number of its own, as in a longer one. A date is no such number.
const PRIVATE_IP =
  /(?<!\d)(?<!(?:^|[^a-z0-9_-])\d{1,3}\.)(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{1,3}\.\d{1,3}(?!\.?\d)/gi;
const MAC_ADDRESS = /\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b/gi;
const LOCAL_HOST = /\b[a-z0-9-]+\.(?:lan|home\.arpa|internal|localdomain)\b/gi;
/**
 * Lists kept in base64 so this file names none of what it looks for: a
 * search of the repo for one of them should find nothing.
 */
const encoded = (b64: string) => Buffer.from(b64, "base64").toString();
/** Platforms that only a home server or private network runs. */
const HOME_SERVER = new RegExp(
  `\\b(?:${encoded("dW5yYWlkfHByb3htb3h8dHJ1ZW5hc3xwZnNlbnNlfG9wbnNlbnNlfHN5bm9sb2d5fHRhaWxzY2FsZXx0YWlsbmV0fGhvbWVsYWJ8aG9tZSBhc3Npc3RhbnR8dHNcLm5ldA==")})\\b`,
  "gi",
);
/** An AI assistant credited or named. */
const AI_CREDIT = new RegExp(
  `\\b(?:${encoded("Y2xhdWRlfGNoYXRncHR8Y29waWxvdHxjb2RleA==")}|co-author(?:ed)-by|(?:generated|written) (?:with|by) (?:an? )?(?:ai|assistant|model|llm|gpt\\S*|chatbot)|ai[- ]assisted)\\b|\\.${encoded("Y2xhdWRl")}\\b`,
  "gi",
);
const PLACEHOLDER_USERS = new Set([
  "someone",
  "testperson",
  "sam",
  "you",
  "user",
  "username",
  "name",
  "me",
  "runner",
  "example",
  "shared",
  "public",
  "bob",
  "alice",
]);

/** "fern dot quill at inkwell dot io" as written: fern.quill@inkwell.io. */
const writtenAddress = (local: string, domain: string) =>
  `${local
    .replace(/ dot /gi, ".")
    .replace(/ underscore /gi, "_")
    .replace(
      / (?:dash|hyphen) /gi,
      "-",
    )}@${domain.replace(/ dot /gi, ".")}`.toLowerCase();
const emailAllowed = (addr: string) => {
  const domain = addr.slice(addr.indexOf("@") + 1);
  return allow.exact.has(addr) || allowedDomain(domain);
};

/** What on one line gives someone away. Values are never returned. */
function scanLine(line: string, file = ""): string[] {
  const kinds: string[] = [];
  for (const re of termPatterns)
    if (re.test(line)) kinds.push("the pusher's own name or machine");
  for (const re of dictPatterns)
    if (re.test(line)) kinds.push("a word from the pusher's own dictionary");
  for (const m of foreignLocale(file) ? [] : line.matchAll(PERSON)) {
    const [a, b] = [m[1].toLowerCase(), m[2].toLowerCase()];
    if (allow.exact.has(`${a} ${b}`)) continue;
    // A name-only word ("Lovelace") is a name; an everyday one ("Will",
    // "Book") is a name only beside a name-only word.
    const nameOnly = (w: string) =>
      (GIVEN.has(w) || SURNAMES.has(w)) && !COMMON.has(w);
    const unknown = (w: string) =>
      !COMMON.has(w) && !GIVEN.has(w) && !SURNAMES.has(w);
    if (
      (GIVEN.has(a) && nameOnly(b)) ||
      (nameOnly(a) && SURNAMES.has(b)) ||
      (unknown(a) && nameOnly(b) && GIVEN.has(b))
    )
      kinds.push("a person's name");
  }
  for (const m of line.matchAll(NAME_ADDRESS)) {
    const [a, b] = [m[1].toLowerCase(), m[2].toLowerCase()];
    const domain = (m[3] ?? m[4] ?? "").replace(/ dot /gi, ".");
    if (allow.exact.has(`${a} ${b}`) || allowedDomain(domain)) continue;
    if (GIVEN.has(a) || SURNAMES.has(b))
      kinds.push("a person's name as an address");
  }
  for (const m of line.matchAll(SPOKEN_EMAIL)) {
    const addr = writtenAddress(m[1], m[2]);
    // "work at example.io" is a sentence; "fern.quill at example.io" and
    // "fern at example dot io" are addresses.
    const spoken =
      / dot /i.test(m[2]) ||
      /[._]| (?:dot|underscore|dash|hyphen) /i.test(m[1]);
    if (spoken && /\.[a-z]{2,}$/.test(addr) && !emailAllowed(addr))
      kinds.push("a spoken email address");
  }
  for (const m of line.matchAll(HOME_PATH))
    if (
      !PLACEHOLDER_USERS.has(m[1].toLowerCase()) &&
      !allow.exact.has(m[0].toLowerCase())
    )
      kinds.push("a home folder path");
  for (const m of line.matchAll(PRIVATE_IP))
    if (!allow.exact.has(m[0])) kinds.push("a private IP address");
  for (const m of line.matchAll(MAC_ADDRESS))
    if (!allow.exact.has(m[0].toLowerCase())) kinds.push("a MAC address");
  for (const m of line.matchAll(LOCAL_HOST))
    if (!allow.exact.has(m[0].toLowerCase())) kinds.push("a local host name");
  for (const m of line.matchAll(HOME_SERVER))
    if (!allow.exact.has(m[0].toLowerCase()))
      kinds.push("a home-server platform");
  for (const m of line.matchAll(AI_CREDIT))
    if (!allow.exact.has(m[0].toLowerCase()))
      kinds.push("an AI assistant named");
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

/** Lock files list package names and hashes, nothing a person wrote. */
const skipPath = (path: string) =>
  path.endsWith(".lock") || allow.paths.some((p) => path.startsWith(p));

/** What a path itself gives away. Names in it are parted by marks a sentence
 * doesn't have, so it is read as written and with those as spaces. Each is read
 * without its extensions too, which hide an address or a number before them, and
 * from each number on. */
const scanPath = (path: string) => {
  const names = [path];
  for (let name = path; /[^/]\.[^./]*$/.test(name); )
    names.push((name = name.replace(/\.[^./]*$/, "")));
  // A number before an address ("backup.2.<address>") is no part of it here.
  for (const name of [...names])
    for (const { index } of name.matchAll(/(?<=\.)\d/g))
      names.push(name.slice(index));
  return [
    ...new Set(
      names
        .flatMap((name) => [name, name.replace(/[_\-/]+/g, " ")])
        .flatMap((text) => scanLine(text, path)),
    ),
  ];
};

/** The path to print, without the parts that give something away. */
const shownPath = (path: string) => {
  if (scanPath(path).length === 0) return path;
  const parts = path
    .split("/")
    .map((part) => (scanPath(part).length > 0 ? "(hidden)" : part));
  // What only shows across parts, as a home folder does, takes the whole path.
  const shown = parts.join("/");
  return scanPath(shown).length > 0 ? "(hidden)" : shown;
};

/** Reports each path in a list that git ended with NULs. */
function scanPaths(
  list: string,
  prefix: string,
  seen: Set<string>,
  out: Finding[],
) {
  for (const path of list.split("\0")) {
    if (!path || seen.has(path) || allow.paths.some((p) => path.startsWith(p)))
      continue;
    seen.add(path);
    for (const kind of scanPath(path))
      out.push({
        where: `${prefix}${shownPath(path)}`,
        kind: `${kind} in the file's name`,
      });
  }
}

/**
 * Added lines of base..head, with their file and line number: first the net
 * change, then each commit's own, since a detail that a later commit removes
 * is still pushed with the commit that added it. An empty base means every
 * commit reachable from head.
 */
function scanDiff(base: string, head: string, out: Finding[]) {
  // The prefixes are spelled out: the file names are read by them, and a
  // user's git config can change or drop them.
  const options = [
    "--no-color",
    "--no-ext-diff",
    "-U0",
    "--inter-hunk-context=0",
    "--no-renames",
    "--src-prefix=a/",
    "--dst-prefix=b/",
  ];
  const added = ["--no-renames", "--diff-filter=A", "--name-only", "-z"];
  const seen = new Set<string>();
  const seenPaths = new Set<string>();
  if (base) {
    scanPaths(git("diff", ...added, base, head), "", seenPaths, out);
    scanPatch(git("diff", ...options, base, head), "", seen, out);
  }
  const commits = git(
    "rev-list",
    "--reverse",
    base ? `${base}..${head}` : head,
  );
  for (const sha of commits.split("\n").filter(Boolean)) {
    // A merge is compared with its first parent.
    const show = (...how: string[]) =>
      git("show", "-m", "--first-parent", "--root", "--format=", ...how, sha);
    const prefix = `commit ${sha.slice(0, 7)}, `;
    scanPaths(show(...added), prefix, seenPaths, out);
    scanPatch(show(...options), prefix, seen, out);
  }
}

const ESCAPES: Record<string, number> = {
  a: 7,
  b: 8,
  t: 9,
  n: 10,
  v: 11,
  f: 12,
  r: 13,
};

/**
 * The path as it is on disk. Git puts a name with unusual characters in quotes
 * and writes its bytes as escapes (core.quotePath).
 */
function unquotePath(path: string): string {
  if (!path.startsWith('"') || !path.endsWith('"')) return path;
  const bytes: number[] = [];
  const parts = path.slice(1, -1).matchAll(/\\([0-7]{3})|\\(.)|([^\\]+)/g);
  for (const [, octal, escaped, plain] of parts) {
    if (octal) bytes.push(parseInt(octal, 8));
    else if (escaped) bytes.push(ESCAPES[escaped] ?? escaped.charCodeAt(0));
    else bytes.push(...Buffer.from(plain));
  }
  return Buffer.from(bytes).toString("utf8");
}

/** Scans a patch's added lines; `seen` skips a line reported before. */
function scanPatch(
  patch: string,
  prefix: string,
  seen: Set<string>,
  out: Finding[],
) {
  let file = "";
  let lineNo = 0;
  // Lines the current hunk still holds. Only outside a hunk is "+++" a header:
  // inside one it is an added line that starts with "++".
  let removed = 0;
  let added = 0;
  for (const line of patch.split("\n")) {
    if (removed <= 0 && added <= 0) {
      if (line.startsWith("+++ ")) {
        // Git ends a name holding a space with a tab.
        const path = unquotePath(line.slice(4).replace(/\t$/, ""));
        file = path.startsWith("b/") ? path.slice(2) : "";
      }
      const hunk = line.match(/^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
      if (hunk) {
        removed = Number(hunk[1] ?? 1);
        lineNo = Number(hunk[2]);
        added = Number(hunk[3] ?? 1);
      }
      continue;
    }
    // A context line counts for both sides.
    if (line.startsWith(" ") || line === "") {
      removed--;
      added--;
      lineNo++;
      continue;
    }
    if (line.startsWith("-")) removed--;
    if (!line.startsWith("+")) continue;
    added--;
    if (!file || skipPath(file)) continue;
    const text = `${file}\n${line}`;
    if (!seen.has(text)) {
      seen.add(text);
      for (const kind of scanLine(line.slice(1), file))
        out.push({ where: `${prefix}${shownPath(file)}:${lineNo}`, kind });
    }
    lineNo++;
  }
}

/** Every file name in a tree, and every line of its text files. */
function scanTree(rev: string, out: Finding[]) {
  const names = git("ls-tree", "-r", "--name-only", "-z", rev);
  scanPaths(names, "", new Set(), out);
  const grep = spawnSync("git", ["grep", "-I", "-n", "-e", "", rev], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 1 << 30,
  });
  // 1 is an empty tree; anything else read nothing.
  if (grep.error || (grep.status !== 0 && grep.status !== 1))
    throw new Error(`git grep failed: ${grep.error ?? grep.stderr}`);
  for (const line of grep.stdout.split("\n")) {
    const m = line.match(/^[^:]+:("(?:\\.|[^"\\])*"|[^:]+):(\d+):(.*)$/);
    if (!m) continue;
    const path = unquotePath(m[1]);
    if (skipPath(path)) continue;
    for (const kind of scanLine(m[3], path))
      out.push({ where: `${shownPath(path)}:${m[2]}`, kind });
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
  // The whole tree holds the product names a dictionary shares with the app
  // (a model it ships); only what a push adds is held to the dictionary.
  loadDictionary(args[1] ?? "HEAD");
  scanTree(args[1] ?? "HEAD", findings);
} else {
  const head = args[1] ?? "HEAD";
  let base = args[0];
  // A new branch, or a force push whose old tip isn't here: only history that
  // origin/main already holds is trusted. A local branch or a parent commit
  // may never have been pushed, so without that every commit reachable from
  // head is scanned.
  if (!base || !isCommit(base)) {
    const fork = isCommit("origin/main")
      ? spawnSync("git", ["merge-base", head, "origin/main"], {
          cwd: ROOT,
          encoding: "utf8",
        }).stdout.trim()
      : "";
    const headSha = git("rev-parse", `${head}^{commit}`).trim();
    base = fork !== headSha ? fork : "";
  }
  loadDictionary(base || null);
  scanDiff(base, head, findings);
  scanCommits([base ? `${base}..${head}` : head], findings);
}

if (findings.length) {
  console.error(
    `Personal details found (${findings.length}). Values are hidden; open each place to see it.`,
  );
  for (const f of findings) console.error(`  ${f.where}  ${f.kind}`);
  console.error(
    "Take them out and use invented ones. Something made up that still trips it goes in scripts/privacy-allow.txt.",
  );
  process.exit(1);
}
console.log(
  `No personal details (${terms.length} identity terms, ${dictPatterns.length} dictionary words checked).`,
);
