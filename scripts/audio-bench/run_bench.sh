#!/usr/bin/env bash
# Runs the audio benchmark end to end: models, remote clips, noise mixes, the
# gw_bench runner for every model and profile, then the scorer.
#
#   GW_BENCH_CACHE=/path bash scripts/audio-bench/run_bench.sh           # full run
#   GW_BENCH_CACHE=/path bash scripts/audio-bench/run_bench.sh --smoke   # committed clips only
#
# Env: GW_BENCH_CACHE (default ~/.cache/gw-bench), GW_BENCH_OUT (default
# ./bench-out), HF_TOKEN (optional, read by huggingface_hub, never printed),
# GW_BENCH_MODEL (smoke: a model file to use instead of downloading).
# Extra arguments after --smoke or on their own go to score.py.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
export GW_BENCH_CACHE="${GW_BENCH_CACHE:-$HOME/.cache/gw-bench}"
out="${GW_BENCH_OUT:-$repo/bench-out}"
audio="$repo/src-tauri/tests/audio"
smoke=0
if [ "${1:-}" = "--smoke" ]; then smoke=1; shift; fi
mkdir -p "$GW_BENCH_CACHE" "$out"
# The runner starts from src-tauri, so every path it gets is a full one.
GW_BENCH_CACHE="$(cd "$GW_BENCH_CACHE" && pwd)"
out="$(cd "$out" && pwd)"
py() { uv run --no-project --with-requirements "$here/requirements.txt" python "$@"; }

manifests=("$audio/real.jsonl" "$audio/synthetic.jsonl")
if [ "$smoke" = 1 ]; then
  # Five committed clips from five sets, one model, the default profile.
  py - "$audio" "$out/smoke.jsonl" <<'PY'
import json, sys
from pathlib import Path
audio, out = Path(sys.argv[1]), Path(sys.argv[2])
rows = [json.loads(l) for f in ("real", "synthetic") for l in (audio / f"{f}.jsonl").read_text().splitlines() if l.strip()]
picked = []
for name in ("librispeech_clean", "librispeech_other", "fleurs_en", "synthetic_marks", "synthetic_numbers"):
    row = next(r for r in rows if r["set"] == name)
    picked.append({**row, "path": str(audio / row["path"])})
out.write_text("".join(json.dumps(r) + "\n" for r in picked))
PY
  manifests=("$out/smoke.jsonl")
  models=(parakeet-tdt-0.6b-v2)
  profiles=(default)
  # The smoke run never downloads a model: point it at one that is already on disk.
  [ -n "${GW_BENCH_MODEL:-}" ] || { echo "smoke needs GW_BENCH_MODEL=/path/to/model.gguf" >&2; exit 2; }
  GW_BENCH_MODEL="$(cd "$(dirname "$GW_BENCH_MODEL")" && pwd)/$(basename "$GW_BENCH_MODEL")"
else
  py "$here/fetch_models.py"
  py "$here/fetch_remote.py"
  py "$here/noise_mix.py" --audio "$audio"
  manifests+=("$GW_BENCH_CACHE/clips/remote.jsonl" "$GW_BENCH_CACHE/clips/noise.jsonl")
  models=(parakeet-tdt-0.6b-v2 whisper-small.en moonshine-base)
  profiles=(default verbatim jargon)
fi

# Through cargo, which points the program at the speech library built beside it.
bench() { ( cd "$repo/src-tauri" && cargo run --release --locked --example gw_bench -- "$@" ); }
args=()
for m in "${manifests[@]}"; do args+=(--manifest "$m"); done

hyps=()
for model in "${models[@]}"; do
  if [ "$smoke" = 1 ]; then
    path="$GW_BENCH_MODEL"
  else
    path="$(py -c "import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])" "$GW_BENCH_CACHE/models.json" "$model")"
  fi
  for profile in "${profiles[@]}"; do
    file="$out/${model}__${profile}.json"
    bench --model "$path" --model-id "$model" "${args[@]}" \
      --profile "$here/profiles/$profile.json" --out "$file"
    hyps+=("$file")
  done
done

score=(--hyps "${hyps[@]}" --baseline "$here/baseline.json" --out "$out/score.json")
if [ "$smoke" = 1 ]; then score+=(--partial); fi
py "$here/score.py" "${score[@]}" "$@"
