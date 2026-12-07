"""Builds the real-speech clips that are committed to the repo: 20 LibriSpeech
test-clean, 20 test-other and 30 FLEURS en_us test clips, as 16 kHz mono FLAC
plus src-tauri/tests/audio/real.jsonl. Revisions and sha256 are pinned here.

Run it with HF_HOME pointing at a scratch directory and delete that directory
afterwards; the datasets are large and are not kept:

  HF_HOME=/tmp/gw_hf uv run --no-project --with-requirements requirements.txt \
      python build_committed_clips.py --out ../../src-tauri/tests/audio
"""

from __future__ import annotations

import argparse
import csv
import random
import tarfile
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq

from common import decode_bytes, hf_fetch, to_mono_16k, write_flac, write_manifest, RATE

LIBRI_REV = "71cacbfb7e2354c4226d01e70d77d5fca3d04ba1"
LIBRI = {
    "librispeech_clean": ("clean/test/0000.parquet", "7113aa4c3cf963fb54697145719a7725f984c8836d1c494a554cbb9f1a017df0"),
    "librispeech_other": ("other/test/0000.parquet", "38e0c86a8104585c577badd707ca4331e20fa2c645f46180af0b7bcdecff9249"),
}
FLEURS_REV = "70bb2e84b976b7e960aa89f1c648e09c59f894dd"
FLEURS_TAR_SHA = "d9c2e37b41aacd41bc283554a0a82b5476b36887049774ecb2819dcaaa55a356"
SEED = 20260101
MIN_SECS, MAX_SECS = 3.0, 14.0


def librispeech(out: Path, n: int) -> list[dict]:
    rows: list[dict] = []
    for set_name, (filename, sha) in LIBRI.items():
        path = hf_fetch("dataset", "openslr/librispeech_asr", LIBRI_REV, filename, sha)
        table = pq.read_table(path, columns=["audio", "text", "speaker_id", "chapter_id", "id"]).to_pylist()
        pool = []
        for row in table:
            samples, rate = decode_bytes(row["audio"]["bytes"])
            secs = len(samples) / rate
            if MIN_SECS <= secs <= MAX_SECS:
                pool.append((row, samples, rate))
        random.Random(SEED).shuffle(pool)
        seen_speakers: set[int] = set()
        picked = []
        for item in pool:
            speaker = item[0]["speaker_id"]
            if speaker in seen_speakers:
                continue
            seen_speakers.add(speaker)
            picked.append(item)
            if len(picked) == n:
                break
        for row, samples, rate in sorted(picked, key=lambda item: item[0]["id"]):
            rel = f"{set_name}/{row['id']}.flac"
            write_flac(out / rel, to_mono_16k(samples, rate))
            rows.append(
                {
                    "id": f"{set_name}/{row['id']}",
                    "path": rel,
                    "reference": row["text"].lower().capitalize(),
                    "reference_cased": False,
                    "set": set_name,
                    "tags": ["read", "english"],
                    "profiles": ["default"],
                    "source": f"openslr/librispeech_asr@{LIBRI_REV[:10]} {filename}",
                }
            )
    return rows


def fleurs(out: Path, n: int) -> list[dict]:
    tsv = hf_fetch("dataset", "google/fleurs", FLEURS_REV, "data/en_us/test.tsv", None)
    tar_path = hf_fetch("dataset", "google/fleurs", FLEURS_REV, "data/en_us/audio/test.tar.gz", FLEURS_TAR_SHA)
    entries = []
    with tsv.open(encoding="utf-8", newline="") as handle:
        for line in csv.reader(handle, delimiter="\t", quoting=csv.QUOTE_NONE):
            if len(line) < 6:
                continue
            _id, name, raw, norm, _chars, samples_n = line[:6]
            secs = int(samples_n) / RATE
            if MIN_SECS <= secs <= MAX_SECS:
                entries.append({"id": _id, "name": name, "raw": raw.strip(), "secs": secs})
    random.Random(SEED).shuffle(entries)
    chosen, sentences = [], set()
    for entry in entries:
        if entry["raw"] in sentences:
            continue
        sentences.add(entry["raw"])
        chosen.append(entry)
        if len(chosen) == n:
            break
    by_name = {entry["name"]: entry for entry in chosen}
    rows: list[dict] = []
    with tarfile.open(tar_path, "r:gz") as tar:
        for member in tar:
            name = Path(member.name).name
            if name not in by_name:
                continue
            entry = by_name[name]
            samples, rate = decode_bytes(tar.extractfile(member).read())
            rel = f"fleurs_en/{entry['id']}_{Path(name).stem}.flac"
            write_flac(out / rel, to_mono_16k(samples, rate))
            rows.append(
                {
                    "id": f"fleurs_en/{entry['id']}_{Path(name).stem}",
                    "path": rel,
                    "reference": entry["raw"].replace("\u2014", "-").replace("\u2013", "-"),  # no dash characters in committed files
                    "reference_cased": True,
                    "set": "fleurs_en",
                    "tags": ["read", "english", "cased"],
                    "profiles": ["default"],
                    "source": f"google/fleurs@{FLEURS_REV[:10]} en_us test",
                }
            )
    rows.sort(key=lambda row: row["id"])
    return rows


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    rows = librispeech(args.out, 20) + fleurs(args.out, 30)
    write_manifest(args.out / "real.jsonl", rows)
    print(f"wrote {len(rows)} clips")


if __name__ == "__main__":
    main()
