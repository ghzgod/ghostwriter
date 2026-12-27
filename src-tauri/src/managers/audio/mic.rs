//! Opening a microphone on the recorder, and reading a recording back off it.

use crate::audio_toolkit::CaptureSink;
use crate::notices::NoticeCode;
use ghostwriter_recorder::{Channels, EndReason, ErrorKind, Recorder, RecorderConfig};
use log::{error, warn};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A microphone whose stream is running, recording or not.
pub struct OpenMicrophone {
    pub recorder: Recorder<CaptureSink>,
    /// Raised when this recorder fails. Per recorder, so a late failure
    /// handler cannot condemn its replacement.
    failed: Arc<AtomicBool>,
}

impl OpenMicrophone {
    pub fn needs_reopen(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn condemn(&self) {
        self.failed.store(true, Ordering::Release);
    }
}

/// Everything that decides how the recorder is opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicSpec {
    /// Recorder device id; `None` is the system default.
    pub device: Option<String>,
    /// Zero-based input channel; `None` mixes all of them down.
    pub channel: Option<u16>,
    /// Hold a Bluetooth headset on this Mac while open.
    pub take_headset: bool,
    /// Chunk size, matched to the detector's frame size.
    pub chunk_frames: usize,
}

impl MicSpec {
    /// The same microphone with every channel mixed.
    fn mixed(&self) -> Self {
        Self {
            channel: None,
            ..self.clone()
        }
    }

    /// 16 kHz speech audio in detector-sized chunks.
    pub fn to_config(&self) -> RecorderConfig {
        let mut cfg = RecorderConfig::speech();
        cfg.channels = self.channel.map_or(Channels::MixToMono, Channels::Only);
        cfg.device = self.device.clone();
        cfg.take_headset = self.take_headset;
        cfg.frames_per_chunk = Some(self.chunk_frames);
        cfg
    }
}

fn open(spec: &MicSpec) -> Result<OpenMicrophone, ghostwriter_recorder::Error> {
    let failed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&failed);
    // The recorder logs the failure itself; the next start rebuilds the
    // stream, and a recording in progress keeps what it already captured.
    let recorder = Recorder::open_with_failure_handler(spec.to_config(), move |_| {
        flag.store(true, Ordering::Release)
    })?;
    Ok(OpenMicrophone { recorder, failed })
}

/// Opens on the requested channel, or mixes all channels when the device
/// does not have it (a different microphone than the one it was chosen on).
pub fn open_on_channel(spec: &MicSpec) -> Result<OpenMicrophone, ghostwriter_recorder::Error> {
    match open(spec) {
        Err(error) if error.kind() == ErrorKind::InvalidChannel => {
            warn!("{error}; averaging all input channels instead");
            open(&spec.mixed())
        }
        other => other,
    }
}

/// What a stopped recording yields.
pub struct Finished {
    pub samples: Vec<f32>,
    /// The detector the recording borrowed; `None` when it went down with a
    /// lost sink.
    pub vad: Option<crate::audio_toolkit::CaptureVad>,
    /// Every sample was exactly zero.
    pub input_silent: bool,
    /// The recording ended early or lost some sound on the way.
    pub cut_short: bool,
}

/// Stops the recording on `mic` and unpacks it, marking the microphone
/// failed when it died underneath the recording.
pub fn finish(mic: &OpenMicrophone) -> Finished {
    let stopped = match mic.recorder.stop() {
        Ok(stopped) => stopped,
        Err(e) => {
            error!("Failed to stop recording: {e}");
            if e.kind() != ErrorKind::NotRecording {
                mic.condemn();
            }
            return Finished {
                samples: Vec::new(),
                vad: None,
                input_silent: false,
                cut_short: e.kind() != ErrorKind::NotRecording,
            };
        }
    };
    if let EndReason::RecorderFailed(error) = &stopped.end_reason {
        mic.condemn();
        warn!("Recording cut short by a microphone failure; keeping the audio before it: {error}");
    } else if let EndReason::SinkPanicked(why) = &stopped.end_reason {
        error!("Recording cut short; audio processing panicked: {why}");
    }
    if stopped.dropped_frames > 0 {
        warn!(
            "Recording completed after dropping {} microphone frames",
            stopped.dropped_frames
        );
    }
    let cut_short = !stopped.is_complete();
    let captured = stopped.sink.finish();
    Finished {
        samples: captured.samples,
        vad: Some(captured.vad),
        input_silent: captured.input_silent,
        cut_short,
    }
}

/// The notice for each way opening or starting can fail. A missing chosen
/// microphone falls back to the default, so `DeviceUnavailable` can only mean
/// there is no input device at all.
fn notice_for(kind: Option<ErrorKind>) -> NoticeCode {
    match kind {
        Some(ErrorKind::PermissionDenied) => NoticeCode::MicPermissionDenied,
        Some(ErrorKind::DeviceUnavailable) => NoticeCode::NoMicrophone,
        Some(_) | None => NoticeCode::RecordingFailed,
    }
}

/// The notice to raise for a recording that could not start.
pub fn recording_notice_code(error: &anyhow::Error) -> NoticeCode {
    notice_for(
        error
            .downcast_ref::<ghostwriter_recorder::Error>()
            .map(|e| e.kind()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error from a request the recorder rejects before touching a device.
    fn rejected_request() -> ghostwriter_recorder::Error {
        let zero_rate = RecorderConfig {
            sample_rate: Some(0),
            ..RecorderConfig::speech()
        };
        Recorder::<CaptureSink>::open(zero_rate)
            .err()
            .expect("a 0 Hz output rate should be rejected")
    }

    #[test]
    fn recorder_errors_are_classified_through_added_context() {
        let error = rejected_request();
        assert_eq!(error.kind(), ErrorKind::UnsupportedFormat);
        let wrapped = anyhow::Error::new(error).context("Failed to start recorder");
        assert_eq!(recording_notice_code(&wrapped), NoticeCode::RecordingFailed);
        assert_eq!(
            wrapped
                .downcast_ref::<ghostwriter_recorder::Error>()
                .map(ghostwriter_recorder::Error::kind),
            Some(ErrorKind::UnsupportedFormat)
        );
    }

    #[test]
    fn errors_from_outside_the_recorder_are_unknown() {
        assert_eq!(
            recording_notice_code(&anyhow::anyhow!("Already recording")),
            NoticeCode::RecordingFailed
        );
    }

    fn spec(device: Option<&str>, channel: Option<u16>, headset: bool, chunk: usize) -> MicSpec {
        MicSpec {
            device: device.map(str::to_string),
            channel,
            take_headset: headset,
            chunk_frames: chunk,
        }
    }

    #[test]
    fn mixing_all_channels_is_the_default_shape() {
        let cfg = spec(None, None, false, 480).to_config();
        assert_eq!(cfg.channels, Channels::MixToMono);
        assert_eq!(
            (cfg.sample_rate, cfg.frames_per_chunk),
            (Some(16_000), Some(480))
        );
        assert!(cfg.device.is_none());
    }

    #[test]
    fn one_channel_and_device_carry_into_the_config() {
        let cfg = spec(Some("id"), Some(1), false, 256).to_config();
        assert_eq!(cfg.channels, Channels::Only(1));
        assert_eq!(cfg.device.as_deref(), Some("id"));
        assert_eq!(cfg.frames_per_chunk, Some(256));
    }

    #[test]
    fn only_airpods_mode_takes_the_headset() {
        assert!(!spec(None, None, false, 480).to_config().take_headset);
        assert!(spec(None, None, true, 480).to_config().take_headset);
    }

    #[test]
    fn the_fallback_spec_keeps_everything_but_the_channel() {
        let original = spec(Some("id"), Some(3), true, 512);
        let mixed = original.mixed();
        assert_eq!(mixed, spec(Some("id"), None, true, 512));
    }

    #[test]
    fn every_failure_kind_maps_to_a_notice() {
        assert_eq!(
            notice_for(Some(ErrorKind::PermissionDenied)),
            NoticeCode::MicPermissionDenied
        );
        assert_eq!(
            notice_for(Some(ErrorKind::DeviceUnavailable)),
            NoticeCode::NoMicrophone
        );
        assert_eq!(
            notice_for(Some(ErrorKind::InvalidChannel)),
            NoticeCode::RecordingFailed
        );
        assert_eq!(
            notice_for(Some(ErrorKind::NotRecording)),
            NoticeCode::RecordingFailed
        );
        assert_eq!(notice_for(None), NoticeCode::RecordingFailed);
    }
}
