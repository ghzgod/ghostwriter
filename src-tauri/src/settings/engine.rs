//! Speech engine choices: unloading, hardware, voice detection, language.

use serde::{Deserialize, Serialize};
use specta::Type;

/// How long an idle model stays in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelUnloadTimeout {
    #[default]
    Never,
    Immediately,
    Min2,
    Min5,
    Min10,
    Min15,
    Hour1,
    /// Only offered in debug mode.
    Sec15,
}

impl ModelUnloadTimeout {
    /// Whole minutes. `Immediately` and the debug `Sec15` report 0 and are
    /// handled by their callers.
    pub fn to_minutes(self) -> Option<u64> {
        match self {
            Self::Never => None,
            Self::Immediately | Self::Sec15 => Some(0),
            Self::Min2 => Some(2),
            Self::Min5 => Some(5),
            Self::Min10 => Some(10),
            Self::Min15 => Some(15),
            Self::Hour1 => Some(60),
        }
    }

    pub fn to_seconds(self) -> Option<u64> {
        match self {
            Self::Sec15 => Some(15),
            Self::Immediately => Some(0),
            other => other.to_minutes().map(|minutes| minutes * 60),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscribeAcceleratorSetting {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VadBackend {
    #[default]
    Silero,
    Earshot,
}

/// When the app's own language detector chooses the language for Auto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageDetectionMode {
    /// Only for models that cannot detect the language themselves.
    #[default]
    WhenNeeded,
    /// For every non-streaming model, limited to the languages the person
    /// speaks.
    Always,
}

/// Allowed length of the detector's listening window, in seconds. Shorter than
/// two it guesses, and it only scores the first thirty.
pub const LANGUAGE_DETECTION_WINDOW_SECS: std::ops::RangeInclusive<u32> = 2..=30;

/// Samples per second the detector is fed.
pub(super) const DETECTION_SAMPLE_RATE: usize = 16_000;
