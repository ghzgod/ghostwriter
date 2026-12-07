# Audio test clips: attribution

Everything in this directory is test data for the audio benchmark
(`scripts/audio-bench/`). The clips are 16 kHz mono FLAC. Real-speech clips are
re-encoded from the source audio (decoded, downmixed, resampled if needed);
their content is otherwise unmodified.

## LibriSpeech test-clean and test-other (`librispeech_clean/`, `librispeech_other/`)

20 clips of each. Licensed CC BY 4.0
(<https://creativecommons.org/licenses/by/4.0/>).
Source: <https://huggingface.co/datasets/openslr/librispeech_asr>, revision
`71cacbfb7e2354c4226d01e70d77d5fca3d04ba1`. Original corpus: V. Panayotov,
G. Chen, D. Povey and S. Khudanpur, "LibriSpeech: an ASR corpus based on public
domain audio books", ICASSP 2015. The reference text is the corpus transcript,
lower-cased with a leading capital.

## FLEURS en_us test (`fleurs_en/`)

30 clips. Licensed CC BY 4.0. Source:
<https://huggingface.co/datasets/google/fleurs>, revision
`70bb2e84b976b7e960aa89f1c648e09c59f894dd`, `data/en_us`. Original corpus:
A. Conneau et al., "FLEURS: Few-shot Learning Evaluation of Universal
Representations of Speech", 2022. The reference is the corpus
`raw_transcription`, which is cased and punctuated, so these clips also feed the
raw cased-and-punctuated check.

## Synthetic clips (`synthetic/`)

40 clips made by `scripts/audio-bench/synth.py` with the Kokoro-82M text to
speech model (Apache 2.0, <https://huggingface.co/hexgrad/Kokoro-82M>) on a
local server. The spoken text and the written reference for each clip are in
`synthetic.jsonl`. No human recording is involved.

## Manifests

`real.jsonl` and `synthetic.jsonl` list every clip with its reference, set,
tags and the settings profiles it runs under.

## Downloaded at CI time, never committed

These are fetched by `scripts/audio-bench/fetch_remote.py` and
`noise_mix.py` into a runner cache, pinned by revision and sha256
(`scripts/audio-bench/remote_sets.json`):

- VoiceCodeBench, <https://huggingface.co/datasets/besimple-ai/voice-code-bench>.
  Non-audio materials are MIT. The audio may be used, copied, modified and
  distributed provided it is not used for voice cloning and the dataset's
  license and copyright notice travel with any copy. The fetch script copies the
  dataset's `LICENSE` next to the clips it downloads. Scored against the
  `canonical` transcript.
- EdAcc, <https://huggingface.co/datasets/edinburghcstr/edacc>, CC BY-SA 4.0.
  A. Sanabria et al., "The Edinburgh International Accents of English Corpus",
  ICASSP 2023.
- DisfluencySpeech, <https://huggingface.co/datasets/amaai-lab/DisfluencySpeech>,
  Apache 2.0. K. Wang and D. Herremans, 2024.
- OpenSLR 28, RIRS_NOISES, <https://www.openslr.org/28/>, Apache 2.0. T. Ko,
  V. Peddinti, D. Povey, M. Seltzer and S. Khudanpur, "A study on data
  augmentation of reverberant speech for robust speech recognition", ICASSP 2017.

Earnings-21 and Earnings-22 (no stated license), TED-LIUM, SPGISpeech, Common
Voice and ESC-50 are deliberately not used.

## Scoring code

`scripts/audio-bench/plain_normalizer.py` is the project's own text normalizer.
`jiwer` (Apache 2.0) is installed from `requirements.txt`.
