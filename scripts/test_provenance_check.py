import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import provenance_check as pc  # noqa: E402


def make_code(prefix, n=40, shape=0):
    out = []
    for i in range(n):
        if shape == 0:
            out.append(
                f"fn {prefix}_calc_{i}(input: u32, extra: u32) -> u32 {{\n"
                f"    let total = input * {i + 3} + extra;\n"
                f"    if total > {i * 7 + 11} {{ return total - {i + 1}; }}\n"
                f"    total + {i + 2}\n}}\n"
            )
        else:
            out.append(
                f"pub async fn {prefix}_walk_{i}(items: &[String]) -> Vec<String> {{\n"
                f"    let mut seen = Vec::new();\n"
                f"    for entry in items.iter().rev() {{\n"
                f"        match entry.len() {{ {i} => seen.push(entry.clone()), _ => continue }}\n"
                f"    }}\n    seen\n}}\n"
            )
    return "\n".join(out)


class Fixture:
    def __init__(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = os.path.join(self.tmp.name, "base")
        self.repo = os.path.join(self.tmp.name, "repo")
        os.makedirs(self.base)
        os.makedirs(self.repo)

    def put(self, which, rel, text):
        p = os.path.join(self.base if which == "base" else self.repo, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as fh:
            fh.write(text)

    def run(self, extra=None, env_words=None):
        out = os.path.join(self.tmp.name, "rep.json")
        argv = ["--baseline", self.base, "--root", self.repo, "--out", out,
                "--allow", os.path.join(self.tmp.name, "allow.txt")] + (extra or [])
        old = os.environ.get("PROVENANCE_FORBIDDEN_WORDS")
        if env_words is not None:
            os.environ["PROVENANCE_FORBIDDEN_WORDS"] = env_words
        else:
            os.environ.pop("PROVENANCE_FORBIDDEN_WORDS", None)
        try:
            import io, contextlib
            with contextlib.redirect_stdout(io.StringIO()):
                code = pc.main(argv)
        finally:
            if old is None:
                os.environ.pop("PROVENANCE_FORBIDDEN_WORDS", None)
            else:
                os.environ["PROVENANCE_FORBIDDEN_WORDS"] = old
        with open(out) as fh:
            return code, json.load(fh)


class ProvenanceTests(unittest.TestCase):
    def setUp(self):
        self.f = Fixture()
        self.addCleanup(self.f.tmp.cleanup)
        self.f.put("base", "src/a.rs", make_code("alpha"))

    def test_identical_file_flagged(self):
        self.f.put("repo", "src/a.rs", make_code("alpha"))
        code, rep = self.f.run()
        self.assertEqual(code, 1)
        row = rep["files"][0]
        self.assertGreater(row["raw_pct"], 90)
        self.assertIn("raw", row["flags"])

    def test_renamed_identifiers_flagged_on_structure(self):
        self.f.put("repo", "src/a.rs", make_code("zebra").replace("input", "qq").replace("total", "tt").replace("extra", "xx"))
        code, rep = self.f.run()
        row = rep["files"][0]
        self.assertLess(row["raw_pct"], 10)
        self.assertGreater(row["structure_pct"], 25)
        self.assertIn("structure", row["flags"])
        self.assertEqual(code, 1)

    def test_rewritten_file_passes(self):
        self.f.put("repo", "src/a.rs", make_code("omega", shape=1))
        code, rep = self.f.run()
        self.assertEqual(code, 0, rep["files"])
        self.assertEqual(rep["files_over_threshold"], 0)

    def test_allowlist_respected(self):
        self.f.put("repo", "vendor/lib/a.rs", make_code("alpha"))
        with open(os.path.join(self.f.tmp.name, "allow.txt"), "w") as fh:
            fh.write("# vendored\nvendor/lib/\n")
        code, rep = self.f.run()
        self.assertEqual(code, 0)
        self.assertEqual(rep["files_scanned"], 0)

    def test_forbidden_word_found(self):
        self.f.put("repo", "notes.md", "this mentions zebrafoo once\n" + "word " * 5)
        code, rep = self.f.run(env_words="zebrafoo,other")
        self.assertEqual(code, 1)
        self.assertEqual(rep["forbidden_hits"][0]["path"], "notes.md")
        self.assertEqual(rep["forbidden_hits"][0]["word_index"], 0)

    def test_word_list_contents_not_scanned(self):
        path = "src-tauri/src/audio_toolkit/common_english_words.txt"
        self.f.put("repo", path, "apple\nzebrafooish\n")
        code, rep = self.f.run(env_words="zebrafoo")
        self.assertEqual([h for h in rep["forbidden_hits"] if h["path"] == path], [])

    def test_six_line_run_flagged(self):
        shared = "".join(
            f"    let value_{i} = compute_something_long({i}, other_argument);\n" for i in range(6)
        )
        self.f.put("base", "src/b.rs", make_code("bbase", 30, 1) + "\nfn shared_part() {\n" + shared + "}\n")
        self.f.put("repo", "src/b.rs", make_code("bnew", 30, 0) + "\nfn another_one() {\n" + shared + "}\n")
        code, rep = self.f.run(["--max-total", "100"])
        row = [r for r in rep["files"] if r["path"] == "src/b.rs"][0]
        self.assertGreaterEqual(row["longest_run"], 6)
        self.assertIn("run", row["flags"])
        self.assertEqual(code, 1)

    def test_comments_ignored(self):
        raw, _ = pc.tokenize("// hi there\nlet x = 1; /* c */", ".rs")
        self.assertEqual(raw, ["let", "x", "=", "1", ";"])


if __name__ == "__main__":
    unittest.main()
