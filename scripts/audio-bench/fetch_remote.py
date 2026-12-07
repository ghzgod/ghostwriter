"""Downloads the clips that are not committed (VoiceCodeBench, EdAcc,
DisfluencySpeech) into $GW_BENCH_CACHE, pinned by revision and sha256, and
writes $GW_BENCH_CACHE/clips/remote.jsonl. Nothing here is committed or kept
in the repo. HF_TOKEN, if set, is read by huggingface_hub and never printed.

  GW_BENCH_CACHE=/path uv run --no-project --with-requirements requirements.txt \
      python fetch_remote.py
"""

from __future__ import annotations

import json
import os
import random
from pathlib import Path

import pyarrow.parquet as pq
import soundfile as sf

from common import decode_bytes, env_dir, hf_fetch, to_mono_16k, write_flac, write_manifest

HERE = Path(__file__).resolve().parent
MIN_SECS, MAX_SECS = 3.0, 20.0


def row(clip_id: str, rel: str, reference: str, set_name: str, tags: list[str], profile: str, cased: bool, source: str) -> dict:
    return {
        "id": clip_id,
        "path": rel,
        "reference": reference,
        "reference_cased": cased,
        "set": set_name,
        "tags": tags,
        "profiles": [profile],
        "source": source,
    }


def voice_code(cfg: dict, clips: Path) -> list[dict]:
    repo, rev = cfg["repo"], cfg["revision"]
    meta_path = hf_fetch("dataset", repo, rev, cfg["metadata"]["file"], cfg["metadata"]["sha256"])
    canonical = {}
    for line in meta_path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            item = json.loads(line)
            canonical[item["audio_id"]] = item["transcripts"]["canonical"]
    # The dataset's license must travel with its audio.
    license_path = hf_fetch("dataset", repo, rev, "LICENSE", None)
    (clips / "voice_code").mkdir(parents=True, exist_ok=True)
    (clips / "voice_code" / "LICENSE").write_text(license_path.read_text(encoding="utf-8"), encoding="utf-8")
    rows = []
    for item in cfg["files"]:
        wav = hf_fetch("dataset", repo, rev, item["file"], item["sha256"])
        samples, rate = sf.read(str(wav), dtype="float32")
        rel = f"voice_code/{item['audio_id']}.flac"
        write_flac(clips / rel, to_mono_16k(samples, rate))
        rows.append(row(f"voice_code/{item['audio_id']}", rel, canonical[item["audio_id"]], "voice_code",
                        ["code", "dictation"], "default", True, f"{repo}@{rev[:10]}"))
    return rows


def edacc(cfg: dict, clips: Path) -> list[dict]:
    path = hf_fetch("dataset", cfg["repo"], cfg["revision"], cfg["file"], cfg["sha256"])
    table = pq.read_table(path, columns=["speaker", "text", "accent", "audio"]).to_pylist()
    random.Random(cfg["seed"]).shuffle(table)
    rows, speakers = [], set()
    for item in table:
        text = (item["text"] or "").strip()
        if not text or any(ch in text for ch in "<>[]{}") or item["speaker"] in speakers:
            continue
        samples, rate = decode_bytes(item["audio"]["bytes"])
        if not MIN_SECS <= len(samples) / rate <= MAX_SECS:
            continue
        speakers.add(item["speaker"])
        name = f"{len(rows):02d}_{item['speaker']}"
        rel = f"edacc/{name}.flac"
        write_flac(clips / rel, to_mono_16k(samples, rate))
        rows.append(row(f"edacc/{name}", rel, text, "edacc", ["accent", str(item["accent"]).replace(" ", "_")],
                        "default", False, f"{cfg['repo']}@{cfg['revision'][:10]}"))
        if len(rows) == cfg["clips"]:
            break
    return rows


def disfluency(cfg: dict, clips: Path) -> list[dict]:
    path = hf_fetch("dataset", cfg["repo"], cfg["revision"], cfg["file"], cfg["sha256"])
    table = pq.read_table(path, columns=["audio", "transcript_a", "transcript_c"]).to_pylist()
    random.Random(cfg["seed"]).shuffle(table)
    rows, picked = [], 0
    for item in table:
        verbatim, cleaned = (item["transcript_a"] or "").strip(), (item["transcript_c"] or "").strip()
        if not verbatim or not cleaned:
            continue
        samples, rate = decode_bytes(item["audio"]["bytes"])
        if not MIN_SECS <= len(samples) / rate <= MAX_SECS:
            continue
        name = f"{picked:02d}"
        rel = f"disfluency/{name}.flac"
        write_flac(clips / rel, to_mono_16k(samples, rate))
        source = f"{cfg['repo']}@{cfg['revision'][:10]}"
        # The cleaned path scores against transcript_c with fillers removed;
        # the verbatim path against transcript_a with fillers kept.
        rows.append(row(f"disfluency_clean/{name}", rel, cleaned, "disfluency_clean", ["disfluent"], "default", False, source))
        rows.append(row(f"disfluency_verbatim/{name}", rel, verbatim, "disfluency_verbatim", ["disfluent"], "verbatim", False, source))
        picked += 1
        if picked == cfg["clips"]:
            break
    return rows


def main() -> None:
    cache = env_dir("GW_BENCH_CACHE")
    os.environ.setdefault("HF_HOME", str(cache / "hf"))
    pins = json.loads((HERE / "remote_sets.json").read_text(encoding="utf-8"))
    clips = cache / "clips"
    rows = voice_code(pins["voice_code"], clips) + edacc(pins["edacc"], clips) + disfluency(pins["disfluency"], clips)
    write_manifest(clips / "remote.jsonl", rows)
    print(f"remote clips: {len(rows)} manifest rows")


if __name__ == "__main__":
    main()
