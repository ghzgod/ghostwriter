#!/usr/bin/env python3
"""Provenance gate: measure how much of this codebase still matches a baseline.

The baseline is an earlier copy of the code (a git revision of this repo, a
directory, or a shallow clone from a URL held in CI configuration). Each source
file is tokenized and fingerprinted with winnowing (MOSS style), once on the raw
token stream and once on a normalized stream where identifiers and literals are
replaced by placeholders. A file's score is the share of its fingerprints that
also occur anywhere in the baseline. The longest identical run of meaningful
lines against its best-matching baseline file is reported as well.

Flags: shared raw % > --max-file, structural % > --max-structure, identical run
>= --max-run lines, whole-codebase raw % > --max-total, or any forbidden word.
Python 3 standard library only.
"""
from __future__ import annotations

import argparse
import collections
import difflib
import fnmatch
import json
import os
import re
import subprocess
import sys
import tempfile
import zlib

K = 25
WINDOW = 40
MOD = (1 << 61) - 1
BASE = 1000003

SOURCE_EXTS = {
    ".rs", ".ts", ".tsx", ".js", ".css", ".html", ".json", ".sh", ".yml",
    ".yaml", ".md", ".toml", ".svg",
}
HASH_COMMENT_EXTS = {".sh", ".yml", ".yaml", ".toml"}
SLASH_COMMENT_EXTS = {".rs", ".ts", ".tsx", ".js", ".css"}
MARKUP_EXTS = {".md", ".html", ".svg"}
LOCKFILE_NAMES = {
    "package-lock.json", "bun.lock", "bun.lockb", "yarn.lock",
    "pnpm-lock.yaml", "cargo.lock", "flake.lock",
}
KEYWORDS = set(
    """as async await break const continue crate else enum extern false fn for if impl
    in let loop match mod move mut pub ref return self Self static struct super trait
    true type unsafe use where while dyn abstract class default delete do export
    extends finally function import instanceof interface new null of private protected
    public readonly switch this throw try typeof undefined var void with yield catch
    case from then fi done esac elif echo set""".split()
)

TOKEN_RE = re.compile(
    r"""
    (?P<blockc>/\*.*?\*/)
  | (?P<htmlc><!--.*?-->)
  | (?P<linec>//[^\n]*)
  | (?P<hashc>\#[^\n]*)
  | (?P<str>"(?:\\.|[^"\\])*"|`(?:\\.|[^`\\])*`|'(?:\\.|[^'\\\n])'|'(?:\\.|[^'\\\n]){2,}')
  | (?P<num>\d[\w.]*)
  | (?P<id>[A-Za-z_$][\w$]*)
  | (?P<punct>\S)
    """,
    re.X | re.S,
)


def ext_of(path: str) -> str:
    return os.path.splitext(path)[1].lower()


def tokenize(text: str, ext: str) -> tuple[list[str], list[str]]:
    """Return (raw tokens, normalized tokens) with comments removed."""
    raw: list[str] = []
    norm: list[str] = []
    slash = ext in SLASH_COMMENT_EXTS
    hashc = ext in HASH_COMMENT_EXTS
    markup = ext in MARKUP_EXTS
    for m in TOKEN_RE.finditer(text):
        kind = m.lastgroup
        tok = m.group()
        if kind == "blockc":
            if slash or ext == ".json":
                continue
            kind = "punct"
            tok = tok[0]
        elif kind == "htmlc":
            if markup:
                continue
            tok = tok[0]
            kind = "punct"
        elif kind == "linec":
            if slash:
                continue
            # not a comment in this language: treat as punctuation tokens
            tok = "/"
            kind = "punct"
        elif kind == "hashc":
            if hashc:
                continue
            tok = "#"
            kind = "punct"
        if kind == "str":
            raw.append(tok)
            norm.append("STR")
        elif kind == "num":
            raw.append(tok)
            norm.append("NUM")
        elif kind == "id":
            raw.append(tok)
            norm.append(tok if tok in KEYWORDS else "ID")
        else:
            raw.append(tok)
            norm.append(tok)
    return raw, norm


def winnow(tokens: list[str]) -> set[int]:
    n = len(tokens)
    if n < K:
        return set()
    ids = [zlib.crc32(t.encode("utf-8", "replace")) + 1 for t in tokens]
    top = pow(BASE, K - 1, MOD)
    h = 0
    for i in range(K):
        h = (h * BASE + ids[i]) % MOD
    hashes = [h]
    for i in range(K, n):
        h = ((h - ids[i - K] * top) * BASE + ids[i]) % MOD
        hashes.append(h)
    out: set[int] = set()
    if len(hashes) <= WINDOW:
        out.add(min(hashes))
        return out
    dq: collections.deque[int] = collections.deque()
    for i, v in enumerate(hashes):
        while dq and hashes[dq[-1]] >= v:
            dq.pop()
        dq.append(i)
        if dq[0] <= i - WINDOW:
            dq.popleft()
        if i >= WINDOW - 1:
            out.add(hashes[dq[0]])
    return out


PUNCT_ONLY = re.compile(r"^[\W_]+$")


def meaningful_lines(text: str, ext: str) -> list[str]:
    out = []
    for line in text.splitlines():
        s = line.strip()
        if len(s) < 12 or PUNCT_ONLY.match(s):
            continue
        if ext in SLASH_COMMENT_EXTS and s.startswith(("//", "/*", "*")):
            continue
        if ext in HASH_COMMENT_EXTS and s.startswith("#"):
            continue
        out.append(re.sub(r"\s+", " ", s))
    return out


def longest_run(a: list[str], b: list[str]) -> int:
    if not a or not b:
        return 0
    sm = difflib.SequenceMatcher(None, a, b, autojunk=False)
    return max((blk.size for blk in sm.get_matching_blocks()), default=0)


def eligible(path: str, text: str | None = None) -> bool:
    p = path.replace(os.sep, "/")
    low = p.lower()
    name = low.rsplit("/", 1)[-1]
    ext = ext_of(low)
    if ext not in SOURCE_EXTS or name in LOCKFILE_NAMES:
        return False
    if ext == ".json" and ("/locales/" in "/" + low or "translation" in name):
        return False
    if any(seg in ("node_modules", "target", "dist") for seg in low.split("/")):
        return False
    if ext == ".svg" and text is not None and text.count("\n") + 1 <= 20:
        return False
    return True


def read_text(path: str) -> str | None:
    try:
        with open(path, "rb") as fh:
            data = fh.read()
    except OSError:
        return None
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", "replace")


def allowed(path: str, patterns: list[str]) -> bool:
    p = path.replace(os.sep, "/")
    for pat in patterns:
        if pat.endswith("/"):
            if p.startswith(pat) or ("/" + pat) in ("/" + p):
                return True
        elif fnmatch.fnmatch(p, pat) or fnmatch.fnmatch(p.rsplit("/", 1)[-1], pat):
            return True
        elif p.startswith(pat.rstrip("/") + "/"):
            return True
    return False


def load_allow(path: str | None) -> list[str]:
    if not path or not os.path.exists(path):
        return []
    pats = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            s = line.strip()
            if s and not s.startswith("#"):
                pats.append(s)
    return pats


def git(args: list[str], cwd: str | None = None, check: bool = True) -> bytes:
    r = subprocess.run(["git"] + args, cwd=cwd, capture_output=True)
    if check and r.returncode != 0:
        # never echo args (a clone URL may hold credentials)
        raise RuntimeError("git command failed: " + (args[0] if args else ""))
    return r.stdout


def walk_files(root: str) -> list[str]:
    out = []
    for dp, dn, fn in os.walk(root):
        dn[:] = [d for d in dn if d not in (".git", "node_modules", "target", "dist")]
        for f in fn:
            out.append(os.path.relpath(os.path.join(dp, f), root).replace(os.sep, "/"))
    return sorted(out)


def repo_files(root: str) -> list[str]:
    try:
        raw = git(["ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=root)
        files = [f for f in raw.decode("utf-8", "replace").split("\0") if f]
        return sorted(f for f in files if os.path.isfile(os.path.join(root, f)))
    except (RuntimeError, OSError):
        return walk_files(root)


def baseline_from_dir(d: str) -> dict[str, str]:
    out = {}
    for rel in walk_files(d):
        if not eligible(rel):
            continue
        t = read_text(os.path.join(d, rel))
        if t is not None and eligible(rel, t):
            out[rel] = t
    return out


def baseline_from_git(rev: str, root: str) -> dict[str, str]:
    names = git(["ls-tree", "-r", "-z", "--name-only", rev], cwd=root).decode("utf-8", "replace").split("\0")
    out = {}
    for rel in names:
        if not rel or not eligible(rel):
            continue
        r = subprocess.run(["git", "show", f"{rev}:{rel}"], cwd=root, capture_output=True)
        if r.returncode != 0 or b"\0" in r.stdout[:8192]:
            continue
        t = r.stdout.decode("utf-8", "replace")
        if eligible(rel, t):
            out[rel] = t
    return out


def baseline_from_url(url: str, ref: str | None) -> dict[str, str]:
    with tempfile.TemporaryDirectory(prefix="prov_base_") as tmp:
        git(["init", "-q", tmp])
        if ref:
            git(["fetch", "-q", "--depth", "1", url, ref], cwd=tmp)
        else:
            git(["fetch", "-q", "--depth", "1", url, "HEAD"], cwd=tmp)
        git(["checkout", "-q", "FETCH_HEAD"], cwd=tmp)
        shutil_rm = os.path.join(tmp, ".git")
        # drop history so nothing but the tree is read
        subprocess.run(["rm", "-rf", shutil_rm], check=False)
        return baseline_from_dir(tmp)


# Plain dictionary word lists: an ordinary English word that happens to
# contain a forbidden word is expected there, so their contents are not
# scanned (their paths still are).
# The catalog names the public repos models are downloaded from.
# The MIT license keeps the original copyright line, which names its author.
WORD_LIST_FILES = frozenset({"src-tauri/src/audio_toolkit/common_english_words.txt", "LICENSE", "src-tauri/src/catalog/catalog.json"})


def scan_forbidden(root: str, files: list[str], words: list[str]) -> list[dict]:
    """Case-insensitive scan of every text file and path. Words are never echoed."""
    hits = []
    low = [w.lower() for w in words if w.strip()]
    if not low:
        return hits
    for rel in files:
        pl = rel.lower()
        for i, w in enumerate(low):
            if w in pl:
                hits.append({"path": rel, "line": 0, "word_index": i})
        if rel in WORD_LIST_FILES:
            continue
        full = os.path.join(root, rel)
        try:
            if os.path.getsize(full) > 8_000_000:
                continue
        except OSError:
            continue
        t = read_text(full)
        if t is None:
            continue
        tl = t.lower()
        for i, w in enumerate(low):
            pos = tl.find(w)
            seen = 0
            while pos != -1 and seen < 5:
                hits.append({"path": rel, "line": t.count("\n", 0, pos) + 1, "word_index": i})
                seen += 1
                pos = tl.find(w, pos + 1)
    return hits


def pct(a: int, b: int) -> float:
    return round(100.0 * a / b, 2) if b else 0.0


def analyze(root: str, baseline: dict[str, str], allow: list[str], words: list[str],
            thresholds: dict) -> dict:
    # index baseline
    raw_idx: dict[int, set[int]] = collections.defaultdict(set)
    norm_idx: dict[int, set[int]] = collections.defaultdict(set)
    bnames = sorted(baseline)
    for bi, name in enumerate(bnames):
        r, n = tokenize(baseline[name], ext_of(name))
        for h in winnow(r):
            raw_idx[h].add(bi)
        for h in winnow(n):
            norm_idx[h].add(bi)

    files = repo_files(root)
    rows = []
    tot_raw = shared_raw = tot_norm = shared_norm = 0
    for rel in files:
        if allowed(rel, allow):
            continue
        if not eligible(rel):
            continue
        t = read_text(os.path.join(root, rel))
        if t is None or not eligible(rel, t):
            continue
        ext = ext_of(rel)
        r, n = tokenize(t, ext)
        fr, fn_ = winnow(r), winnow(n)
        if not fr and not fn_:
            continue
        hit_r = [h for h in fr if h in raw_idx]
        hit_n = [h for h in fn_ if h in norm_idx]
        tot_raw += len(fr)
        shared_raw += len(hit_r)
        tot_norm += len(fn_)
        shared_norm += len(hit_n)
        votes: collections.Counter = collections.Counter()
        for h in hit_r:
            votes.update(raw_idx[h])
        for h in hit_n:
            votes.update(norm_idx[h])
        cands = [bnames[i] for i, _ in votes.most_common(3)]
        if rel in baseline and rel not in cands:
            cands.append(rel)
        best = None
        run = 0
        mine = meaningful_lines(t, ext)
        for c in cands:
            r_ = longest_run(mine, meaningful_lines(baseline[c], ext_of(c)))
            if best is None or r_ > run:
                best, run = c, r_
        rows.append({
            "path": rel,
            "fingerprints": len(fr),
            "raw_pct": pct(len(hit_r), len(fr)),
            "structure_pct": pct(len(hit_n), len(fn_)),
            "longest_run": run,
            "best_match": best,
        })
    for row in rows:
        reasons = []
        if row["raw_pct"] > thresholds["max_file"]:
            reasons.append("raw")
        if row["structure_pct"] > thresholds["max_structure"]:
            reasons.append("structure")
        if row["longest_run"] >= thresholds["max_run"]:
            reasons.append("run")
        row["flags"] = reasons
    rows.sort(key=lambda r: (r["raw_pct"], r["structure_pct"], r["longest_run"]), reverse=True)
    total_pct = pct(shared_raw, tot_raw)
    forbidden = scan_forbidden(root, files, words)
    flagged = [r for r in rows if r["flags"]]
    failed = bool(flagged) or total_pct > thresholds["max_total"] or bool(forbidden)
    return {
        "thresholds": thresholds,
        "files_scanned": len(rows),
        "baseline_files": len(bnames),
        "total_raw_pct": total_pct,
        "total_structure_pct": pct(shared_norm, tot_norm),
        "files_over_threshold": len(flagged),
        "total_over_threshold": total_pct > thresholds["max_total"],
        "forbidden_hits": forbidden,
        "failed": failed,
        "files": rows,
    }


def render_table(rep: dict, top: int = 40) -> str:
    lines = [
        f"Provenance: {rep['files_scanned']} files scanned against {rep['baseline_files']} baseline files",
        f"Total shared (raw): {rep['total_raw_pct']}%  (limit {rep['thresholds']['max_total']}%)"
        f"   structural: {rep['total_structure_pct']}%",
        f"Files over threshold: {rep['files_over_threshold']}",
        f"Forbidden-word hits: {len(rep['forbidden_hits'])}",
        "",
        f"Top {top} files by shared %",
        "| file | raw % | struct % | run | flags |",
        "| --- | ---: | ---: | ---: | --- |",
    ]
    for r in rep["files"][:top]:
        lines.append(f"| {r['path']} | {r['raw_pct']} | {r['structure_pct']} | {r['longest_run']} | {','.join(r['flags']) or '-'} |")
    for h in rep["forbidden_hits"][:50]:
        lines.append(f"forbidden word #{h['word_index']} in {h['path']}:{h['line']}")
    lines.append("")
    lines.append("RESULT: " + ("FAIL" if rep["failed"] else "PASS"))
    return "\n".join(lines)


def parse_words(file_arg: str | None) -> list[str]:
    if file_arg:
        with open(file_arg, encoding="utf-8") as fh:
            txt = fh.read().replace("\n", ",")
    else:
        txt = os.environ.get("PROVENANCE_FORBIDDEN_WORDS", "")
    return [w.strip() for w in txt.split(",") if w.strip()]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--baseline", metavar="DIR", help="directory holding the baseline source")
    src.add_argument("--baseline-git", metavar="REV", help="read the baseline from a git revision of this repo")
    src.add_argument("--baseline-url", metavar="URL", help="shallow-clone the baseline from this URL")
    ap.add_argument("--baseline-ref", help="ref or commit for --baseline-url")
    ap.add_argument("--root", default=os.getcwd(), help="repo root (default cwd)")
    ap.add_argument("--max-file", type=float, default=10, help="max %% raw fingerprints shared per file")
    ap.add_argument("--max-structure", type=float, default=25, help="max %% structural fingerprints shared per file")
    ap.add_argument("--max-run", type=int, default=6, help="flag at this many identical consecutive meaningful lines")
    ap.add_argument("--max-total", type=float, default=2, help="max %% shared over the whole codebase")
    ap.add_argument("--allow", default=None, help="glob list of excluded third-party paths (default scripts/provenance-allow.txt)")
    ap.add_argument("--forbid-words-file", default=None, help="comma/newline separated words (default env PROVENANCE_FORBIDDEN_WORDS)")
    ap.add_argument("--report", choices=["text", "json"], default="text")
    ap.add_argument("--out", default=None, help="also write the JSON report to this file")
    ap.add_argument("--top", type=int, default=40)
    a = ap.parse_args(argv)

    root = os.path.abspath(a.root)
    allow_path = a.allow or os.path.join(root, "scripts", "provenance-allow.txt")
    allow = load_allow(allow_path)
    try:
        if a.baseline:
            base = baseline_from_dir(a.baseline)
        elif a.baseline_git:
            base = baseline_from_git(a.baseline_git, root)
        else:
            base = baseline_from_url(a.baseline_url, a.baseline_ref)
    except RuntimeError as e:
        print(f"error: could not load baseline ({e})", file=sys.stderr)
        return 2
    if not base:
        print("error: baseline is empty", file=sys.stderr)
        return 2
    thresholds = {"max_file": a.max_file, "max_structure": a.max_structure,
                  "max_run": a.max_run, "max_total": a.max_total}
    rep = analyze(root, base, allow, parse_words(a.forbid_words_file), thresholds)
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fh:
            json.dump(rep, fh, indent=1)
    if a.report == "json":
        print(json.dumps(rep, indent=1))
    else:
        print(render_table(rep, a.top))
    return 1 if rep["failed"] else 0


if __name__ == "__main__":
    sys.exit(main())
