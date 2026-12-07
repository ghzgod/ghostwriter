"""Makes the synthetic benchmark clips with a local speech-API TTS
server (Kokoro-82M, Apache 2.0). The server URL comes from GW_TTS_URL, for
example http://host:port, and is never stored. Output: 16 kHz mono FLAC under
--out/synthetic and --out/synthetic.jsonl (the text manifest).

  GW_TTS_URL=http://host:port uv run --no-project \
      --with-requirements requirements.txt python synth.py --out ../../src-tauri/tests/audio

Each case has the words that are spoken and the written text the app should
produce from them. Voices and speeds cycle, so the same sentence is not always
read the same way.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import urllib.request
from pathlib import Path

from common import decode_bytes, to_mono_16k, write_flac, write_manifest

VOICES = ["af_heart", "af_nicole", "am_adam", "am_michael", "bf_emma", "bm_george", "af_sarah", "am_eric"]
SPEEDS = [1.0, 0.9, 1.1, 1.0, 0.95, 1.05]

# set, profile, spoken words, written reference
CASES: list[tuple[str, str, str, str]] = [
    ("synthetic_marks", "default", "hello comma how are you question mark", "Hello, how are you?"),
    ("synthetic_marks", "default", "thanks for the update period I will review it tomorrow period", "Thanks for the update. I will review it tomorrow."),
    ("synthetic_marks", "default", "the list has apples comma pears comma and plums period", "The list has apples, pears, and plums."),
    ("synthetic_marks", "default", "dear team comma new line please see the notes below period", "Dear team,\nPlease see the notes below."),
    ("synthetic_marks", "default", "end of section period new paragraph the next section starts here period", "End of section.\n\nThe next section starts here."),
    ("synthetic_marks", "default", "that was a great result exclamation mark", "That was a great result!"),
    ("synthetic_marks", "default", "the answer is colon yes", "The answer is: yes"),
    ("synthetic_marks", "default", "open parenthesis see the appendix close parenthesis period", "(See the appendix)."),
    ("synthetic_marks", "default", "he said open quote we ship on friday close quote period", "He said \"we ship on Friday\"."),
    ("synthetic_marks", "default", "first item semicolon second item semicolon third item period", "First item; second item; third item."),
    ("synthetic_jargon", "jargon", "we deploy kubernetes with terraform every friday", "We deploy Kubernetes with Terraform every Friday."),
    ("synthetic_jargon", "jargon", "the postgresql database sits behind nginx", "The PostgreSQL database sits behind Nginx."),
    ("synthetic_jargon", "jargon", "grafana reads the metrics from prometheus", "Grafana reads the metrics from Prometheus."),
    ("synthetic_jargon", "jargon", "redis caches the session tokens", "Redis caches the session tokens."),
    ("synthetic_jargon", "jargon", "ansible configures every debian host", "Ansible configures every Debian host."),
    ("synthetic_jargon", "jargon", "wireshark showed the packet loss", "Wireshark showed the packet loss."),
    ("synthetic_jargon", "jargon", "the oauth token expires after an hour", "The OAuth token expires after an hour."),
    ("synthetic_jargon", "jargon", "docker builds the image and kube cuddle applies it", "Docker builds the image and kubectl applies it."),
    ("synthetic_jargon", "jargon", "node js handles the websocket traffic", "Node.js handles the websocket traffic."),
    ("synthetic_jargon", "jargon", "install rustup and then run the build", "Install Rustup and then run the build."),
    ("synthetic_numbers", "default", "I have twenty one apples and thirty two oranges", "I have 21 apples and 32 oranges."),
    ("synthetic_numbers", "default", "the total is one hundred and fifty dollars", "The total is $150."),
    ("synthetic_numbers", "default", "the meeting is at three thirty p m", "The meeting is at 3:30 PM."),
    ("synthetic_numbers", "default", "twenty five percent of users opted in", "25% of users opted in."),
    ("synthetic_numbers", "default", "the release is on january fifteenth", "The release is on January 15th."),
    ("synthetic_numbers", "default", "version two point five point one is out", "Version 2.5.1 is out."),
    ("synthetic_written_forms", "default", "send it to jane dot doe at example dot org", "Send it to jane.doe@example.org."),
    ("synthetic_written_forms", "default", "write to support at example dot com", "Write to support@example.com."),
    ("synthetic_written_forms", "default", "go to www dot example dot com slash docs", "Go to www.example.com/docs."),
    ("synthetic_written_forms", "default", "the endpoint is api dot example dot com slash v two slash users", "The endpoint is api.example.com/v2/users."),
    ("synthetic_written_forms", "default", "open the repo at git dot example dot org slash team slash project", "Open the repo at git.example.org/team/project."),
    ("synthetic_written_forms", "default", "email first dot last at example dot net", "Email first.last@example.net."),
    ("synthetic_cli", "default", "run docker run dash dash rm dash it ubuntu", "Run docker run --rm -it ubuntu."),
    ("synthetic_cli", "default", "use git commit dash m and then git push", "Use git commit -m and then git push."),
    ("synthetic_cli", "default", "the flag is dash dash verbose", "The flag is --verbose."),
    ("synthetic_cli", "default", "run npm install dash dash save dev", "Run npm install --save-dev."),
    ("synthetic_cli", "default", "type l s dash l a in the folder", "Type ls -la in the folder."),
    ("synthetic_cli", "jargon", "run kube cuddle get pods dash dash all dash namespaces", "Run kubectl get pods --all-namespaces."),
    ("synthetic_cli", "default", "run terraform plan and then terraform apply", "Run terraform plan and then terraform apply."),
    ("synthetic_cli", "default", "set the variable foo equals bar before the build", "Set the variable FOO=bar before the build."),
]


def sanitize(text: str) -> str:
    """One line, no control characters, single spaces."""
    text = re.sub(r"[\x00-\x1f\x7f]", " ", text)
    return re.sub(r"\s+", " ", text).strip()


def speak(base_url: str, text: str, voice: str, speed: float) -> bytes:
    body = json.dumps(
        {"model": "kokoro", "input": text, "voice": voice, "response_format": "wav", "speed": speed}
    ).encode("utf-8")
    request = urllib.request.Request(
        base_url.rstrip("/") + "/v1/audio/speech",
        data=body,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        return response.read()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    base_url = os.environ.get("GW_TTS_URL")
    if not base_url:
        raise SystemExit("set GW_TTS_URL to the TTS server, for example http://host:port")
    rows = []
    counters: dict[str, int] = {}
    for index, (set_name, profile, spoken, reference) in enumerate(CASES):
        voice = VOICES[index % len(VOICES)]
        speed = SPEEDS[index % len(SPEEDS)]
        counters[set_name] = counters.get(set_name, 0) + 1
        name = f"{set_name}_{counters[set_name]:02d}"
        samples, rate = decode_bytes(speak(base_url, sanitize(spoken), voice, speed))
        write_flac(args.out / "synthetic" / f"{name}.flac", to_mono_16k(samples, rate))
        rows.append(
            {
                "id": f"synthetic/{name}",
                "path": f"synthetic/{name}.flac",
                "spoken": sanitize(spoken),
                "reference": reference,
                "reference_cased": True,
                "set": set_name,
                "tags": ["synthetic", "tts", voice, f"speed_{speed}"],
                "profiles": [profile],
                "source": "Kokoro-82M (Apache 2.0)",
            }
        )
        print(f"{name} {voice} x{speed}")
    write_manifest(args.out / "synthetic.jsonl", rows)
    print(f"wrote {len(rows)} clips")


if __name__ == "__main__":
    main()
