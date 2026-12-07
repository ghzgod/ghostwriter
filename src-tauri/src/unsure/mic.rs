//! Mic awareness: what each dictation's microphone and recording looked like,
//! a rolling profile per microphone, and from those whether to trust the
//! words it produced and whether the person should hear about a bad setup.

use serde::{Deserialize, Serialize};

/// Dictations a microphone needs before it is trusted.
pub const MIN_TRUSTED_DICTATIONS: u32 = 20;
/// Untrusted when this dictation's SNR is this far under the mic's median.
pub const SNR_DROP_DB: f32 = 8.0;
/// Untrusted above this share of clipped samples (0.5%).
pub const CLIP_UNTRUSTED: f32 = 0.005;
/// A change in the OS input volume bigger than this resets trust...
pub const VOLUME_CHANGE: f32 = 0.15;
/// ...for this many dictations after it.
pub const UNTRUSTED_AFTER_VOLUME_CHANGE: u32 = 5;
/// A Bluetooth device at or under this rate is a headset in call mode.
pub const BT_CALL_MODE_MAX_HZ: f64 = 16_000.0;
/// A speech level under this (dBFS) is too quiet...
pub const QUIET_DBFS: f32 = -40.0;
/// ...when this many dictations in a row are.
pub const QUIET_RUN: usize = 3;
/// A dictation clipping more than this share distorts (1%).
pub const CLIP_NOTICE: f32 = 0.01;
/// SNR samples needed before the median means anything.
const MIN_SNR_SAMPLES: usize = 5;
/// Dictations of rolling history per mic.
const HISTORY: usize = 25;

/// Samples at or past this magnitude count as clipped.
const CLIP_LEVEL: f32 = 0.99;
/// Analysis frame: 30 ms at 16 kHz.
const FRAME: usize = 480;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transport {
    BuiltIn,
    Usb,
    Bluetooth,
    Aggregate,
    Virtual,
    Other,
    #[default]
    Unknown,
}

impl From<ghostwriter_recorder::TransportKind> for Transport {
    fn from(kind: ghostwriter_recorder::TransportKind) -> Self {
        use ghostwriter_recorder::TransportKind as K;
        match kind {
            K::BuiltIn => Self::BuiltIn,
            K::Usb => Self::Usb,
            K::Bluetooth => Self::Bluetooth,
            K::Aggregate => Self::Aggregate,
            K::Virtual => Self::Virtual,
            K::Other => Self::Other,
            _ => Self::Unknown,
        }
    }
}

/// What the recording's samples measure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStats {
    /// RMS over the speech frames, dBFS.
    pub speech_dbfs: Option<f32>,
    /// RMS of the quietest 10% of frames, dBFS.
    pub noise_floor_dbfs: Option<f32>,
    /// Speech level minus noise floor, dB.
    pub snr_db: Option<f32>,
    /// Share of samples at or past 0.99 in magnitude.
    pub clipping: f32,
}

/// Everything known about the microphone for one dictation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicSnapshot {
    /// Stable id when the recorder has one, else the name.
    pub id: String,
    pub name: String,
    pub transport: Transport,
    pub device_rate_hz: Option<f64>,
    /// OS input volume, 0.0 to 1.0.
    pub os_volume: Option<f32>,
    pub stats: AudioStats,
}

impl MicSnapshot {
    /// A Bluetooth headset running its low-rate call profile.
    pub fn bluetooth_call_mode(&self) -> bool {
        self.transport == Transport::Bluetooth
            && self
                .device_rate_hz
                .is_some_and(|hz| hz <= BT_CALL_MODE_MAX_HZ)
    }
}

fn dbfs(rms: f32) -> f32 {
    20.0 * rms.max(1e-9).log10()
}

fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()
}

/// Measures a 16 kHz mono recording. Speech frames are those 6 dB or more
/// above the noise floor (the samples reach here already trimmed by the
/// recorder's voice detector, so an energy gate finishes the job).
pub fn measure(samples: &[f32]) -> AudioStats {
    if samples.is_empty() {
        return AudioStats::default();
    }
    let clipping =
        samples.iter().filter(|s| s.abs() >= CLIP_LEVEL).count() as f32 / samples.len() as f32;
    let frames: Vec<f32> = samples
        .chunks(FRAME)
        .filter(|c| c.len() == FRAME)
        .map(rms)
        .collect();
    if frames.is_empty() {
        return AudioStats {
            clipping,
            ..Default::default()
        };
    }
    let mut sorted = frames.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let quiet = (sorted.len() / 10).max(1);
    let floor_energy = sorted[..quiet].iter().map(|r| r * r).sum::<f32>() / quiet as f32;
    let floor = floor_energy.sqrt();
    let gate = (floor * 2.0).max(1e-4);
    let speech: Vec<f32> = frames.iter().copied().filter(|r| *r >= gate).collect();
    if speech.is_empty() {
        return AudioStats {
            noise_floor_dbfs: Some(dbfs(floor)),
            clipping,
            ..Default::default()
        };
    }
    let speech_rms = (speech.iter().map(|r| r * r).sum::<f32>() / speech.len() as f32).sqrt();
    let speech_db = dbfs(speech_rms);
    let floor_db = dbfs(floor);
    AudioStats {
        speech_dbfs: Some(speech_db),
        noise_floor_dbfs: Some(floor_db),
        snr_db: Some(speech_db - floor_db),
        clipping,
    }
}

/// One dictation's numbers, kept in the profile.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub speech_dbfs: Option<f32>,
    pub snr_db: Option<f32>,
    pub clipping: f32,
}

/// A microphone's history: rolling numbers, the dictation count, and how its
/// learned pairs fared.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MicProfile {
    pub name: String,
    pub dictations: u32,
    pub recent: Vec<Sample>,
    pub last_volume: Option<f32>,
    /// Dictations still untrusted after a volume change.
    pub untrusted_left: u32,
    pub confirmations: u32,
    pub rejections: u32,
}

/// Why a dictation's words are held to a higher bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntrustedReason {
    NewMic,
    BluetoothCallMode,
    NoisierThanUsual,
    Clipping,
    VolumeChanged,
}

/// The median of `values` (the mean of the middle two for an even count).
pub fn median(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    })
}

impl MicProfile {
    /// Judges this dictation against the profile, then folds it in. Returns
    /// every reason the mic is untrusted for it (empty means trusted).
    pub fn observe(&mut self, snap: &MicSnapshot) -> Vec<UntrustedReason> {
        let mut reasons = Vec::new();
        if self.dictations < MIN_TRUSTED_DICTATIONS {
            reasons.push(UntrustedReason::NewMic);
        }
        if snap.bluetooth_call_mode() {
            reasons.push(UntrustedReason::BluetoothCallMode);
        }
        let snrs: Vec<f32> = self.recent.iter().filter_map(|s| s.snr_db).collect();
        if let (Some(now), true) = (snap.stats.snr_db, snrs.len() >= MIN_SNR_SAMPLES) {
            if let Some(median) = median(&mut snrs.clone()) {
                if now <= median - SNR_DROP_DB {
                    reasons.push(UntrustedReason::NoisierThanUsual);
                }
            }
        }
        if snap.stats.clipping > CLIP_UNTRUSTED {
            reasons.push(UntrustedReason::Clipping);
        }
        let changed = matches!(
            (self.last_volume, snap.os_volume),
            (Some(before), Some(now)) if (now - before).abs() > VOLUME_CHANGE
        );
        if changed {
            // This dictation and the next few.
            self.untrusted_left = UNTRUSTED_AFTER_VOLUME_CHANGE;
            reasons.push(UntrustedReason::VolumeChanged);
        } else if self.untrusted_left > 0 {
            self.untrusted_left -= 1;
            reasons.push(UntrustedReason::VolumeChanged);
        }

        self.name = snap.name.clone();
        self.dictations = self.dictations.saturating_add(1);
        if snap.os_volume.is_some() {
            self.last_volume = snap.os_volume;
        }
        self.recent.push(Sample {
            speech_dbfs: snap.stats.speech_dbfs,
            snr_db: snap.stats.snr_db,
            clipping: snap.stats.clipping,
        });
        if self.recent.len() > HISTORY {
            let extra = self.recent.len() - HISTORY;
            self.recent.drain(..extra);
        }
        reasons
    }
}

/// A setup problem worth telling the person about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicProblem {
    TooQuiet,
    Clipping,
}

/// The problem the profile's latest dictations show, if any. Clipping wins:
/// it ruins the words, while quiet only costs accuracy.
pub fn problem(profile: &MicProfile) -> Option<MicProblem> {
    if profile
        .recent
        .last()
        .is_some_and(|s| s.clipping > CLIP_NOTICE)
    {
        return Some(MicProblem::Clipping);
    }
    let tail = profile.recent.len().checked_sub(QUIET_RUN)?;
    profile.recent[tail..]
        .iter()
        .all(|s| s.speech_dbfs.is_some_and(|db| db < QUIET_DBFS))
        .then_some(MicProblem::TooQuiet)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32, len: usize) -> Vec<f32> {
        (0..len).map(|i| amp * (i as f32 * 0.3).sin()).collect()
    }

    fn snap(snr: f32, clipping: f32, volume: Option<f32>) -> MicSnapshot {
        MicSnapshot {
            id: "m".into(),
            name: "Mic".into(),
            transport: Transport::Usb,
            device_rate_hz: Some(48_000.0),
            os_volume: volume,
            stats: AudioStats {
                speech_dbfs: Some(-20.0),
                noise_floor_dbfs: Some(-20.0 - snr),
                snr_db: Some(snr),
                clipping,
            },
        }
    }

    fn seasoned() -> MicProfile {
        let mut p = MicProfile::default();
        for _ in 0..MIN_TRUSTED_DICTATIONS {
            p.observe(&snap(30.0, 0.0, Some(0.5)));
        }
        p
    }

    #[test]
    fn measures_level_noise_and_clipping() {
        // 1 s of loud speech-like tone over a quiet room.
        let mut audio = tone(0.001, 16_000 / 2);
        audio.extend(tone(0.1, 16_000));
        audio.extend(tone(0.001, 16_000 / 2));
        let stats = measure(&audio);
        let speech = stats.speech_dbfs.unwrap();
        let floor = stats.noise_floor_dbfs.unwrap();
        assert!((-26.0..-20.0).contains(&speech), "speech {speech}");
        assert!(floor < -55.0, "floor {floor}");
        assert!(stats.snr_db.unwrap() > 30.0);
        assert_eq!(stats.clipping, 0.0);

        let clipped = vec![1.0f32; 4800];
        assert!(measure(&clipped).clipping > 0.99);
        assert_eq!(measure(&[]), AudioStats::default());
    }

    #[test]
    fn a_new_mic_is_untrusted_until_twenty_dictations() {
        let mut p = MicProfile::default();
        for _ in 0..MIN_TRUSTED_DICTATIONS {
            let r = p.observe(&snap(30.0, 0.0, Some(0.5)));
            assert!(r.contains(&UntrustedReason::NewMic));
        }
        assert!(p.observe(&snap(30.0, 0.0, Some(0.5))).is_empty());
    }

    #[test]
    fn bluetooth_call_mode_is_untrusted() {
        let mut p = seasoned();
        let mut s = snap(30.0, 0.0, Some(0.5));
        s.transport = Transport::Bluetooth;
        s.device_rate_hz = Some(16_000.0);
        assert!(p.observe(&s).contains(&UntrustedReason::BluetoothCallMode));
        // The same headset at its music rate is fine.
        s.device_rate_hz = Some(48_000.0);
        assert!(p.observe(&s).is_empty());
    }

    #[test]
    fn a_noisy_or_clipping_dictation_is_untrusted() {
        let mut p = seasoned();
        assert!(p
            .observe(&snap(21.0, 0.0, Some(0.5)))
            .contains(&UntrustedReason::NoisierThanUsual));
        assert!(p.observe(&snap(23.0, 0.0, Some(0.5))).is_empty());
        assert!(p
            .observe(&snap(30.0, 0.006, Some(0.5)))
            .contains(&UntrustedReason::Clipping));
        assert!(p.observe(&snap(30.0, 0.004, Some(0.5))).is_empty());
    }

    #[test]
    fn a_volume_change_keeps_the_next_five_untrusted() {
        let mut p = seasoned();
        assert!(p.observe(&snap(30.0, 0.0, Some(0.5))).is_empty());
        // 0.14 is under the 0.15 limit.
        assert!(p.observe(&snap(30.0, 0.0, Some(0.64))).is_empty());
        let jump = p.observe(&snap(30.0, 0.0, Some(0.2)));
        assert!(jump.contains(&UntrustedReason::VolumeChanged));
        for _ in 0..UNTRUSTED_AFTER_VOLUME_CHANGE {
            assert!(p
                .observe(&snap(30.0, 0.0, Some(0.2)))
                .contains(&UntrustedReason::VolumeChanged));
        }
        assert!(p.observe(&snap(30.0, 0.0, Some(0.2))).is_empty());
    }

    #[test]
    fn unknown_volume_never_counts_as_a_change() {
        let mut p = seasoned();
        assert!(p.observe(&snap(30.0, 0.0, None)).is_empty());
        assert_eq!(p.last_volume, Some(0.5));
    }

    #[test]
    fn history_is_capped() {
        let mut p = MicProfile::default();
        for _ in 0..(HISTORY + 10) {
            p.observe(&snap(30.0, 0.0, None));
        }
        assert_eq!(p.recent.len(), HISTORY);
        assert_eq!(p.dictations as usize, HISTORY + 10);
        assert_eq!(
            median(&mut p.recent.iter().filter_map(|s| s.snr_db).collect::<Vec<_>>()),
            Some(30.0)
        );
    }

    #[test]
    fn problems_follow_the_latest_dictations() {
        let mut p = MicProfile::default();
        let quiet = |db: f32| {
            let mut s = snap(30.0, 0.0, None);
            s.stats.speech_dbfs = Some(db);
            s
        };
        p.observe(&quiet(-45.0));
        p.observe(&quiet(-45.0));
        assert_eq!(problem(&p), None);
        p.observe(&quiet(-45.0));
        assert_eq!(problem(&p), Some(MicProblem::TooQuiet));
        p.observe(&quiet(-30.0));
        assert_eq!(problem(&p), None);
        p.observe(&snap(30.0, 0.02, None));
        assert_eq!(problem(&p), Some(MicProblem::Clipping));
        p.observe(&snap(30.0, 0.0, None));
        assert_eq!(problem(&p), None);
    }
}
