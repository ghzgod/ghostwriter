"""Shared helpers for the audio benchmark scripts: pinned HF downloads,
16 kHz mono FLAC writing and manifest lines."""

from __future__ import annotations

import hashlib
import io
import json
import os
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

RATE = 16_000


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def hf_fetch(repo_type: str, repo: str, revision: str, filename: str, sha256: str | None) -> Path:
    """Download one file at a pinned revision into the HF cache (HF_HOME) and
    check its sha256. HF_TOKEN is read from the environment by huggingface_hub
    and never printed."""
    from huggingface_hub import hf_hub_download

    path = Path(hf_hub_download(repo_id=repo, repo_type=repo_type, revision=revision, filename=filename))
    if sha256:
        got = sha256_file(path)
        if got != sha256:
            raise SystemExit(f"sha256 mismatch for {repo}/{filename}: {got} != {sha256}")
    return path


def to_mono_16k(samples: np.ndarray, rate: int) -> np.ndarray:
    if samples.ndim > 1:
        samples = samples.mean(axis=1)
    samples = samples.astype(np.float32)
    if rate != RATE:
        gcd = int(np.gcd(rate, RATE))
        samples = resample_poly(samples, RATE // gcd, rate // gcd).astype(np.float32)
    return np.clip(samples, -1.0, 1.0)


def decode_bytes(data: bytes) -> tuple[np.ndarray, int]:
    samples, rate = sf.read(io.BytesIO(data), dtype="float32", always_2d=False)
    return samples, rate


def write_flac(path: Path, samples: np.ndarray) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(path), samples, RATE, format="FLAC", subtype="PCM_16")


def write_manifest(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")


def read_manifest(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def env_dir(name: str) -> Path:
    value = os.environ.get(name)
    if not value:
        raise SystemExit(f"set {name}")
    path = Path(value)
    path.mkdir(parents=True, exist_ok=True)
    return path
