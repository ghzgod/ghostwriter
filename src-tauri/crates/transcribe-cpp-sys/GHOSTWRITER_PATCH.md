# Ghostwriter patch

This is transcribe-cpp-sys 0.5.0 with two changes. First, `kVocabularyBoost` in `src/arch/parakeet/model.cpp` is 2.0 instead of 3.0. At 3.0 the decoder boost completed sound-alike words into custom dictionary terms (for example "had" became "Grafana"); at 2.0 false swaps dropped to zero on the measured sets while most of the hit gain stayed.

Second, on Linux `bindings/rust/sys/build.rs` turns on `CMAKE_BUILD_WITH_INSTALL_RPATH`, so the build-folder libraries carry only `$ORIGIN` instead of the builder's checkout and SDK paths.

Upgrading the crate means re-applying both.
