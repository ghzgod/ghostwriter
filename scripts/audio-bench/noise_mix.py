"""Builds the noisy and reverberant clips from committed LibriSpeech and FLEURS
clips with noise and real room impulse responses from OpenSLR 28 (RIRS_NOISES,
Apache 2.0). Fixed seed, so every run makes the same audio. The archive is
fetched once into $GW_BENCH_CACHE, pinned by sha256; nothing is committed.

  GW_BENCH_CACHE=/path uv run --no-project --with-requirements requirements.txt \
      python noise_mix.py --audio ../../src-tauri/tests/audio

Output: $GW_BENCH_CACHE/clips/noise/*.flac and $GW_BENCH_CACHE/clips/noise.jsonl
Sets: noise_snr20, noise_snr10, noise_snr5 (8 clips each), reverb_rir (5 clips).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import random
import urllib.request
import zipfile
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import fftconvolve

from common import RATE, env_dir, read_manifest, sha256_file, to_mono_16k, write_flac, write_manifest

HERE = Path(__file__).resolve().parent
SEED = 20260101
SNRS = (20, 10, 5)


def fetch_archive(cache: Path, pin: dict) -> Path:
    target = cache / "rirs_noises.zip"
    if not target.exists() or sha256_file(target) != pin["sha256"]:
        request = urllib.request.Request(pin["url"], headers={"User-Agent": "ghostwriter-bench"})
        with urllib.request.urlopen(request, timeout=600) as response, target.open("wb") as handle:
            digest = hashlib.sha256()
            for block in iter(lambda: response.read(1 << 20), b""):
                handle.write(block)
                digest.update(block)
        if digest.hexdigest() != pin["sha256"]:
            target.unlink()
            raise SystemExit("sha256 mismatch for the RIRS_NOISES archive")
    return target


def rms(x: np.ndarray) -> float:
    return float(np.sqrt(np.mean(np.square(x)) + 1e-12))


def load_wav(path: Path) -> np.ndarray:
    samples, rate = sf.read(str(path), dtype="float32")
    return to_mono_16k(samples, rate)


def mix(speech: np.ndarray, noise: np.ndarray, snr_db: float, rng: random.Random) -> np.ndarray:
    if len(noise) < len(speech):
        noise = np.tile(noise, int(np.ceil(len(speech) / len(noise))))
    start = rng.randrange(0, len(noise) - len(speech) + 1)
    noise = noise[start : start + len(speech)]
    scale = rms(speech) / (rms(noise) * 10 ** (snr_db / 20))
    out = speech + noise * scale
    peak = float(np.max(np.abs(out)))
    return out / peak * 0.95 if peak > 0.95 else out


def reverberate(speech: np.ndarray, rir: np.ndarray) -> np.ndarray:
    rir = rir / (np.linalg.norm(rir) + 1e-12)
    out = fftconvolve(speech, rir)[: len(speech)].astype(np.float32)
    out *= rms(speech) / rms(out)
    peak = float(np.max(np.abs(out)))
    return out / peak * 0.95 if peak > 0.95 else out


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--audio", type=Path, required=True, help="the committed tests/audio directory")
    args = parser.parse_args()
    cache = env_dir("GW_BENCH_CACHE")
    pin = json.loads((HERE / "remote_sets.json").read_text(encoding="utf-8"))["rirs_noises"]
    archive = fetch_archive(cache, pin)
    root = cache / "rirs"
    if not (root / "RIRS_NOISES").exists():
        with zipfile.ZipFile(archive) as bundle:
            wanted = [n for n in bundle.namelist() if "pointsource_noises/" in n or "real_rirs_isotropic_noises/" in n]
            bundle.extractall(root, wanted)
    base = root / "RIRS_NOISES"
    noises = sorted((base / "pointsource_noises").glob("*.wav"))
    rirs = sorted((base / "real_rirs_isotropic_noises").glob("*rir*.wav"))
    if not noises or not rirs:
        raise SystemExit("RIRS_NOISES layout not as expected")

    rng = random.Random(SEED)
    committed = [r for r in read_manifest(args.audio / "real.jsonl")]
    pools = {name: [r for r in committed if r["set"] == name] for name in ("librispeech_clean", "librispeech_other", "fleurs_en")}
    for pool in pools.values():
        pool.sort(key=lambda r: r["id"])
        rng.shuffle(pool)
    base_clips = pools["librispeech_clean"][:2] + pools["librispeech_other"][:2] + pools["fleurs_en"][:4]
    reverb_clips = pools["librispeech_clean"][2:3] + pools["librispeech_other"][2:3] + pools["fleurs_en"][4:7]

    out_dir = cache / "clips" / "noise"
    rows = []
    for snr in SNRS:
        for clip in base_clips:
            speech = load_wav(args.audio / clip["path"])
            noise = load_wav(rng.choice(noises))
            name = f"snr{snr}_{Path(clip['path']).stem}"
            write_flac(out_dir / f"{name}.flac", mix(speech, noise, snr, rng))
            rows.append({**clip, "id": f"noise_snr{snr}/{Path(clip['path']).stem}", "path": f"noise/{name}.flac",
                         "set": f"noise_snr{snr}", "tags": clip["tags"] + [f"snr_{snr}"],
                         "source": clip["source"] + f" + OpenSLR 28 noise at {snr} dB"})
    for clip in reverb_clips:
        speech = load_wav(args.audio / clip["path"])
        rir = load_wav(rng.choice(rirs))
        name = f"rir_{Path(clip['path']).stem}"
        write_flac(out_dir / f"{name}.flac", reverberate(speech, rir))
        rows.append({**clip, "id": f"reverb_rir/{Path(clip['path']).stem}", "path": f"noise/{name}.flac",
                     "set": "reverb_rir", "tags": clip["tags"] + ["real_rir"],
                     "source": clip["source"] + " + OpenSLR 28 real RIR"})
    write_manifest(cache / "clips" / "noise.jsonl", rows)
    print(f"noise clips: {len(rows)} manifest rows")


if __name__ == "__main__":
    main()
