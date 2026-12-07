# ghostwriter-recorder

Microphone capture for Ghostwriter. It opens an input device at its native format and hands the application ordered, fixed-size chunks of audio on a normal thread, resampled and remixed as requested, with failure detection and a dropped-frame count. MIT licensed, see `LICENSE`.
