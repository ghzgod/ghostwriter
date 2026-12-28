"""Downloads the benchmark models listed in the app catalog, by the catalog's
revision and checked against its sha256, into the HF cache under
$GW_BENCH_CACHE, and writes $GW_BENCH_CACHE/models.json (id -> real path).
HF_TOKEN, if set, is read by huggingface_hub and never printed.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

from common import env_dir, hf_fetch

HERE = Path(__file__).resolve().parent
CATALOG = HERE.parent.parent / "src-tauri" / "src" / "catalog" / "catalog.json"
# id in the app catalog, quantization
MODELS = [("parakeet-tdt-0.6b-v2", "Q8_0"), ("whisper-small.en", "Q8_0"), ("moonshine-base", "Q8_0")]


def main() -> None:
    cache = env_dir("GW_BENCH_CACHE")
    os.environ.setdefault("HF_HOME", str(cache / "hf"))
    catalog = {m["id"]: m for m in json.loads(CATALOG.read_text(encoding="utf-8"))["models"]}
    paths = {}
    for model_id, quant in MODELS:
        entry = catalog[model_id]
        file = entry["files"][quant]
        path = hf_fetch("model", entry["downloadRepository"], entry["revision"], file["filename"], file["sha256"])
        paths[model_id] = str(path.resolve())
        print(f"{model_id} {quant} ok")
    (cache / "models.json").write_text(json.dumps(paths, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
