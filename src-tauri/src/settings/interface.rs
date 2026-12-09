//! Window, overlay, sound and logging choices.

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    const NAMES: [&'static str; 5] = ["trace", "debug", "info", "warn", "error"];
    const ORDER: [LogLevel; 5] = [
        LogLevel::Trace,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
    ];
}

/// Stores written by early builds hold a number from 1 to 5; current ones hold
/// a name. Both load, and names ignore case.
impl<'de> Deserialize<'de> for LogLevel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Rank(u64),
            Name(String),
        }

        match Stored::deserialize(deserializer)? {
            Stored::Rank(rank) => usize::try_from(rank)
                .ok()
                .and_then(|r| r.checked_sub(1))
                .and_then(|i| Self::ORDER.get(i).copied())
                .ok_or_else(|| de::Error::invalid_value(de::Unexpected::Unsigned(rank), &"1-5")),
            Stored::Name(name) => {
                let lowered = name.to_lowercase();
                Self::NAMES
                    .iter()
                    .position(|known| *known == lowered)
                    .map(|i| Self::ORDER[i])
                    .ok_or_else(|| de::Error::unknown_variant(&name, &Self::NAMES))
            }
        }
    }
}

impl From<LogLevel> for tauri_plugin_log::LogLevel {
    fn from(level: LogLevel) -> Self {
        use tauri_plugin_log::LogLevel as Plugin;
        match level {
            LogLevel::Trace => Plugin::Trace,
            LogLevel::Debug => Plugin::Debug,
            LogLevel::Info => Plugin::Info,
            LogLevel::Warn => Plugin::Warn,
            LogLevel::Error => Plugin::Error,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OverlayPosition {
    Top,
    // Old stores may say `none`. Whether the overlay shows is `OverlayStyle`'s
    // call now, so the word is accepted here and read as Bottom; the overlay
    // upgrade step looks at the raw text to keep the "hidden" meaning.
    #[serde(alias = "none")]
    Bottom,
    /// Under the notch on a Mac that has one. Anywhere else it acts like Top.
    Notch,
}

/// Which recording overlay shows. Minimal and Live share the pill and Live
/// grows into a panel with the running transcript. None hides the overlay.
/// This does not decide whether the model streams; that follows the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OverlayStyle {
    None,
    Minimal,
    Live,
}

/// The Ghost Bar background when none is chosen.
pub const DEFAULT_OVERLAY_COLOR: &str = "#1c1c1e";

/// The app icon color (graphite), when none is chosen.
pub const DEFAULT_APP_ICON_COLOR: &str = "#2c2c2e";

/// The Ghost Bar opacity, in percent, when none is chosen.
pub const DEFAULT_OVERLAY_OPACITY: u8 = 94;

/// The least opaque the Ghost Bar may be, in percent.
pub const MIN_OVERLAY_OPACITY: u8 = 40;

/// A `#rrggbb` color (any case) as lowercase `#rrggbb`; anything else is None.
pub fn normalize_hex_color(color: &str) -> Option<String> {
    let hex = color.strip_prefix('#')?;
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

/// Keeps an opacity within 40 to 100 percent.
pub fn clamp_overlay_opacity(percent: u8) -> u8 {
    percent.clamp(MIN_OVERLAY_OPACITY, 100)
}

/// Seconds without speech before a dictation is cancelled, when none is chosen.
pub const DEFAULT_SILENCE_TIMEOUT_SECS: u32 = 60;

/// The shortest silence timeout, in seconds.
pub const MIN_SILENCE_TIMEOUT_SECS: u32 = 10;

/// The longest silence timeout, in seconds.
pub const MAX_SILENCE_TIMEOUT_SECS: u32 = 300;

/// Keeps a silence timeout within 10 to 300 seconds.
pub fn clamp_silence_timeout_secs(secs: u32) -> u32 {
    secs.clamp(MIN_SILENCE_TIMEOUT_SECS, MAX_SILENCE_TIMEOUT_SECS)
}

/// Light, dark, or whatever the OS prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundTheme {
    Marimba,
    Pop,
    Chime,
    Ghost,
    Wood,
    Glass,
    Tick,
    Custom,
}

impl SoundTheme {
    fn file_stem(self) -> &'static str {
        match self {
            Self::Marimba => "marimba",
            Self::Pop => "pop",
            Self::Chime => "chime",
            Self::Ghost => "ghost",
            Self::Wood => "wood",
            Self::Glass => "glass",
            Self::Tick => "tick",
            Self::Custom => "custom",
        }
    }

    fn resource(self, cue: &str) -> String {
        format!("resources/sounds/{}_{cue}.wav", self.file_stem())
    }

    pub fn to_start_path(self) -> String {
        self.resource("start")
    }

    pub fn to_stop_path(self) -> String {
        self.resource("stop")
    }
}

/// What the window's close button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseWindowAction {
    /// Hide to the tray or dock and keep running.
    #[default]
    KeepRunning,
    /// Exit.
    Quit,
}

/// When dictation spends less energy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Type, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSaving {
    /// On battery, and harder when the battery is low or the OS saver is on.
    #[default]
    Auto,
    /// Behave as if on battery, whatever the source.
    Always,
    /// Never.
    Off,
}
