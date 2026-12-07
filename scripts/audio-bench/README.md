# Audio benchmark

Transcribes a clip set with the real model and post-processing code, then
scores the text against references. It catches speech-model and pipeline
regressions that the text matrix (`cargo test --lib text_matrix`) cannot see.

## Pieces

- `src-tauri/examples/gw_bench.rs`: headless runner. Takes `--model`,
  `--manifest` (repeatable) and `--profile`, writes hypotheses as JSON.
  Run with `cargo run --release --example gw_bench`.
- `score.py`: normalized WER and CER per set (jiwer plus `plain_normalizer.py`,
  the project's own normalizer: NFKC, lowercase, contractions, digits to words,
  punctuation stripped except in-word apostrophes), and a raw cased-and-punctuated check on sets whose
  references are cased. Compares with `baseline.json` and exits non-zero on a
  regression beyond the per-set tolerance.
- `profiles/`: settings overlays (`default`, `verbatim`, `jargon`).
- `fetch_models.py`, `fetch_remote.py`, `noise_mix.py`: fetch models and the
  clips that are not committed. Pins (revision and sha256) are in
  `remote_sets.json` and `src-tauri/src/catalog/catalog.json`.
- `synth.py`: regenerates the synthetic clips from a local TTS server
  (`GW_TTS_URL`).
- `build_committed_clips.py`: rebuilds the committed LibriSpeech and FLEURS
  clips from the pinned revisions.

Committed clips and their licenses: `src-tauri/tests/audio/NOTICE.md`.

## Run

Python runs under uv with `requirements.txt` (pinned).

    GW_BENCH_CACHE=/path/to/cache bash scripts/audio-bench/run_bench.sh

Output goes to `bench-out/` (or `GW_BENCH_OUT`): one hypotheses JSON per model
and profile, and `score.json`. `HF_TOKEN` is read by huggingface_hub and never
printed.

Local smoke, five committed clips, one model already on disk, nothing downloaded:

    GW_BENCH_MODEL=/path/to/model.gguf GW_BENCH_CACHE=/tmp/x \
      bash scripts/audio-bench/run_bench.sh --smoke

Pass the real path of the model file, not a cache symlink.

## Refresh the baseline

`baseline.json` is provisional: it holds smoke numbers from five clips. To
replace it, take a full CI run (manual dispatch) and, from its artifact or a
local full run:

    uv run --no-project --with-requirements scripts/audio-bench/requirements.txt \
      python scripts/audio-bench/score.py --hyps bench-out/*__*.json --update-baseline

Do not pass `--provisional`. Review the diff; tolerances are per set in the
file. Refresh after an intended model or pipeline change, never to hide a drop.

## Pinning

Hugging Face datasets are pinned by commit revision and the LFS sha256 of each
file (`?blobs=true`). The RIRS_NOISES archive is pinned by sha256. A mismatch
fails the fetch.

## Limits

- Whole-clip decode: clips over 40 s are one decode here, chunked in the app.
- Few clips per set, so small differences are noise; tolerances reflect that.
- Remote-set column names (EdAcc, DisfluencySpeech) follow the dataset cards
  and were not exercised against the real files on the first commit.
- Noise and room mixes use a fixed seed and are built at run time.
