# Third-party notices

Ghostwriter is released under the MIT license in [LICENSE](LICENSE). It started
from an MIT-licensed dictation app, whose copyright line is kept in that file.
The parts below come from other projects and keep their own licenses.

## Fonts

- **Newsreader** (landing page, `site/fonts/`). Copyright 2020 The Newsreader
  Project Authors (<https://github.com/productiontype/Newsreader>). SIL Open
  Font License 1.1, full text in [site/fonts/OFL.txt](site/fonts/OFL.txt).
- **Noto Sans CJK SC** subset (app, `src/assets/fonts/cjk-subset.woff2`).
  Copyright 2014-2021 Adobe (<http://www.adobe.com/>), with Reserved Font Name
  'Source'. SIL Open Font License 1.1 (<https://openfontlicense.org>); the
  license text is also embedded in the font file.
- **Noto Emoji** subset (app, `src/assets/fonts/noto-emoji-folder-icons.woff2`,
  the folder icon picker's glyphs only). Copyright 2013 Google LLC. SIL Open
  Font License 1.1 (<https://openfontlicense.org>); the license text is also
  embedded in the font file.

## Word list

- **SCOWL** English word list (`src-tauri/src/audio_toolkit/common_english_words.txt`).
  Copyright 2000-2018 Kevin Atkinson and others. Terms in
  [common_english_words.LICENSE](src-tauri/src/audio_toolkit/common_english_words.LICENSE).

## Vendored code

Each crate under `src-tauri/crates/` carries its own `LICENSE` file. The speech
engine bindings also list their bundled sources in
[THIRD-PARTY-LICENSES.md](src-tauri/crates/transcribe-cpp-sys/THIRD-PARTY-LICENSES.md).

## Test audio

The benchmark clips in `src-tauri/tests/audio/` (LibriSpeech and FLEURS, CC BY
4.0, plus synthetic speech) are attributed in
[src-tauri/tests/audio/NOTICE.md](src-tauri/tests/audio/NOTICE.md).

## Models

The one bundled model is the Silero VAD voice detector
(`src-tauri/resources/models/`), MIT, Copyright 2020-present Silero Team; its
license is in
[silero_vad/LICENSE](src-tauri/crates/transcribe-cpp-sys/src/third_party/silero_vad/LICENSE).
Speech and Proofreading models are not part of this repository. The app downloads
them on first use, and each keeps its own license.
The default Proofreading model, S1-mini, is Apache-2.0 and is downloaded from
<https://huggingface.co/superwhisper/s1-mini-GGUF>.
