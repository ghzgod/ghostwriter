"""Scores gw-bench hypotheses and compares them with baseline.json.

For every model and set it computes
  * normalized WER and CER (plain_normalizer.py, jiwer), and
  * on sets whose references are cased and punctuated (reference_cased), a raw
    check: WER and CER with no normalization beyond whitespace, plus the share
    of clips that match exactly.

It exits non-zero when a number is worse than the baseline by more than the
set's tolerance, when a clip failed, when nothing could be compared, or when a
baselined set is missing (unless --partial, which also leaves a set with fewer
clips than the baseline uncompared). A clip scored twice for one model and
profile is refused, and so is a new baseline from results with failed clips or
from a partial run.

  python score.py --hyps out/*.json --baseline baseline.json --out score.json
  python score.py --hyps out/*.json --baseline baseline.json --update-baseline
"""

from __future__ import annotations

import argparse
import fnmatch
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import jiwer  # noqa: E402
from plain_normalizer import normalize  # noqa: E402

METRICS = ("wer", "cer", "raw_wer", "raw_cer")


def squash(text: str) -> str:
    return " ".join(text.split())


def corpus_rates(refs: list[str], hyps: list[str]) -> tuple[float, float] | None:
    """Corpus-level WER and CER; clips with an empty reference are skipped."""
    pairs = [(r, h) for r, h in zip(refs, hyps) if r.strip()]
    if not pairs:
        return None
    rs, hs = zip(*pairs)
    return jiwer.wer(list(rs), list(hs)), jiwer.cer(list(rs), list(hs))


def score_set(rows: list[dict]) -> dict:
    refs = [normalize(r["reference"]) for r in rows]
    hyps = [normalize(r.get("hyp", "")) for r in rows]
    out: dict = {"n": len(rows), "errors": sum(1 for r in rows if r.get("error"))}
    rates = corpus_rates(refs, hyps)
    if rates:
        out["wer"], out["cer"] = round(rates[0], 4), round(rates[1], 4)
    cased = [r for r in rows if r.get("reference_cased")]
    if cased:
        raw_refs = [squash(r["reference"]) for r in cased]
        raw_hyps = [squash(r.get("hyp", "")) for r in cased]
        raw = corpus_rates(raw_refs, raw_hyps)
        if raw:
            out["raw_wer"], out["raw_cer"] = round(raw[0], 4), round(raw[1], 4)
        out["raw_exact"] = round(sum(a == b for a, b in zip(raw_refs, raw_hyps)) / len(cased), 4)
    return out


def load_scores(paths: list[Path]) -> dict:
    grouped: dict[str, dict[str, list[dict]]] = {}
    seen: set[tuple[str, ...]] = set()
    for path in paths:
        data = json.loads(path.read_text(encoding="utf-8"))
        model = data["model_id"]
        for row in data["results"]:
            # Twice the same clip would make up for one that is missing.
            clip = (model, str(data.get("profile", "")), row["set"], row["id"])
            if clip in seen:
                raise SystemExit(f"{' / '.join(clip)} is in the results twice ({path})")
            seen.add(clip)
            grouped.setdefault(model, {}).setdefault(row["set"], []).append(row)
    return {
        model: {name: score_set(rows) for name, rows in sorted(sets.items())}
        for model, sets in sorted(grouped.items())
    }


def tolerance_for(baseline: dict, set_name: str, metric: str) -> float:
    tolerances = baseline.get("tolerance", {})
    for pattern, values in tolerances.get("sets", {}).items():
        if fnmatch.fnmatch(set_name, pattern) and metric in values:
            return values[metric]
    return tolerances.get("default", {}).get(metric, 0.02)


def compare(scores: dict, baseline: dict, partial: bool) -> list[str]:
    problems: list[str] = []
    compared = 0
    base_models = baseline.get("models", {})
    for model, sets in scores.items():
        for name, now in sets.items():
            before = base_models.get(model, {}).get(name)
            # A clip that failed to transcribe is a fault, whatever its score.
            if now["errors"]:
                problems.append(f"{model} / {name}: {now['errors']} of {now['n']} clips failed")
            if before is None:
                missing = f"{model} / {name} has no baseline yet"
                if partial:
                    print(f"note: {missing}")
                else:
                    problems.append(missing)
                continue
            if now["n"] < before.get("n", 0):
                # Fewer clips are another sample: their average says nothing
                # against the baseline's, in either direction.
                if partial:
                    print(f"note: {model} / {name}: {now['n']} of {before['n']} clips, not compared")
                    continue
                problems.append(f"{model} / {name}: {now['n']} clips, the baseline has {before['n']}")
            for metric in METRICS:
                if metric in now and metric in before:
                    compared += 1
                    allowed = tolerance_for(baseline, name, metric)
                    if now[metric] - before[metric] > allowed + 1e-9:
                        problems.append(
                            f"{model} / {name}: {metric} {now[metric]:.4f} vs baseline "
                            f"{before[metric]:.4f} (allowed +{allowed:.4f})"
                        )
    if not partial:
        for model, sets in base_models.items():
            if model not in scores:
                problems.append(f"{model}: in the baseline but not scored")
                continue
            for name in sets:
                if name not in scores[model]:
                    problems.append(f"{model} / {name}: in the baseline but not scored")
    if compared == 0 and not partial:
        problems.append("nothing was compared with the baseline")
    return problems


def print_table(scores: dict) -> None:
    for model, sets in scores.items():
        print(f"\n{model}")
        print(f"  {'set':26} {'n':>3} {'wer':>7} {'cer':>7} {'raw_wer':>8} {'raw_cer':>8} {'exact':>6}")
        for name, row in sets.items():
            cells = [f"{row[k]:.4f}" if k in row else "-" for k in ("wer", "cer", "raw_wer", "raw_cer", "raw_exact")]
            print(f"  {name:26} {row['n']:>3} {cells[0]:>7} {cells[1]:>7} {cells[2]:>8} {cells[3]:>8} {cells[4]:>6}")


def same_file(one: Path, other: Path) -> bool:
    if one.exists() and other.exists():
        return one.samefile(other)
    return one.resolve() == other.resolve()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--hyps", nargs="+", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, default=HERE / "baseline.json")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--update-baseline", action="store_true")
    parser.add_argument("--provisional", action="store_true", help="mark the baseline numbers provisional")
    parser.add_argument("--note", default="", help="free text stored with the baseline")
    parser.add_argument("--partial", action="store_true", help="do not fail on baselined sets that were not run")
    args = parser.parse_args()
    # Written before the comparison, so it would be compared with itself.
    if args.out and any(same_file(args.out, path) for path in [args.baseline, *args.hyps]):
        parser.error("--out needs a file of its own, not the baseline or a hypotheses file")

    # A few clips would take the place of the measured sets of the same name.
    if args.update_baseline and args.partial:
        parser.error("--update-baseline needs a full run, not a partial one")

    scores = load_scores(args.hyps)
    print_table(scores)
    if args.out:
        args.out.write_text(json.dumps({"models": scores}, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    baseline = json.loads(args.baseline.read_text(encoding="utf-8")) if args.baseline.exists() else {}
    if args.update_baseline:
        failed = [f"{m} / {name}" for m, sets in scores.items() for name, now in sets.items() if now["errors"]]
        if failed or not scores:
            print("\nbaseline not updated: " + (f"clips failed in {', '.join(failed)}" if failed else "no results"))
            return 1
        baseline.setdefault("tolerance", {"default": {"wer": 0.02, "cer": 0.015, "raw_wer": 0.03, "raw_cer": 0.02}, "sets": {}})
        models = baseline.setdefault("models", {})
        for model, sets in scores.items():
            models.setdefault(model, {}).update(sets)
        baseline["provisional"] = bool(args.provisional)
        baseline["note"] = args.note
        args.baseline.write_text(json.dumps(baseline, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"\nbaseline updated: {args.baseline}")
        return 0

    problems = compare(scores, baseline, args.partial)
    if baseline.get("provisional"):
        print("\nnote: the baseline is provisional (smoke numbers); refresh it from a full CI run")
    if problems:
        print("\nREGRESSIONS")
        for line in problems:
            print("  " + line)
        return 1
    print("\nno regressions against the baseline")
    return 0


if __name__ == "__main__":
    sys.exit(main())
