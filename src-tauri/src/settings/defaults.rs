//! Value factories named by `#[serde(default = "...")]` on `AppSettings`.
//! A key missing from a stored file takes the value returned here.

use super::{
    dictionary::{PartKind, PatternPart, SpokenPattern},
    interface::{LogLevel, OverlayPosition, OverlayStyle, SoundTheme, Theme},
    output::TypingTool,
    retention::HistoryRetention,
    schema::SCHEMA_VERSION,
};
use serde::de::{self, Deserialize, Deserializer};

pub(super) fn yes() -> bool {
    true
}

pub(super) fn no() -> bool {
    false
}

pub(super) fn schema_version() -> u32 {
    SCHEMA_VERSION
}

pub(super) fn hold_threshold_ms() -> u64 {
    300
}

pub(super) fn silence_timeout_secs() -> u32 {
    super::interface::DEFAULT_SILENCE_TIMEOUT_SECS
}

pub(super) fn full_volume() -> f32 {
    1.0
}

pub(super) fn start_sound() -> SoundTheme {
    SoundTheme::Marimba
}

pub(super) fn running_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

pub(super) fn nothing_selected() -> String {
    String::new()
}

pub(super) fn auto_language() -> String {
    "auto".to_owned()
}

pub(super) fn overlay_edge() -> OverlayPosition {
    // Placement only matters while the overlay is visible, and visibility
    // belongs to `overlay_style`, so one answer serves every platform.
    OverlayPosition::Bottom
}

pub(super) fn overlay_look() -> OverlayStyle {
    // Linux ships with the overlay hidden; elsewhere it shows the live panel.
    if cfg!(target_os = "linux") {
        OverlayStyle::None
    } else {
        OverlayStyle::Live
    }
}

pub(super) fn overlay_color() -> String {
    super::interface::DEFAULT_OVERLAY_COLOR.to_owned()
}

pub(super) fn app_icon_color() -> String {
    super::interface::DEFAULT_APP_ICON_COLOR.to_owned()
}

pub(super) fn overlay_opacity() -> u8 {
    super::interface::DEFAULT_OVERLAY_OPACITY
}

pub(super) fn log_level() -> LogLevel {
    LogLevel::Debug
}

pub(super) fn correction_threshold() -> f64 {
    0.18
}

pub(super) fn history_kept() -> HistoryRetention {
    HistoryRetention::Month1
}

pub(super) fn recordings_kept() -> HistoryRetention {
    HistoryRetention::Last5
}

pub(super) fn selected_provider() -> String {
    super::providers::FIRST_PROVIDER_ID.to_owned()
}

pub(super) fn cleanup_time_limit_secs() -> u32 {
    super::cleanup::DEFAULT_CLEANUP_TIME_LIMIT_SECS
}

pub(super) fn unsure_answer_secs() -> u32 {
    super::dictionary::DEFAULT_UNSURE_ANSWER_SECS
}

pub(super) fn unsure_card_limit_secs() -> u32 {
    super::dictionary::DEFAULT_UNSURE_CARD_LIMIT_SECS
}

pub(super) fn ui_language() -> String {
    tauri_plugin_os::locale()
        .map(|tag| tag.replace('_', "-"))
        .unwrap_or_else(|| "en".to_owned())
}

pub(super) fn system_theme() -> Theme {
    Theme::System
}

pub(super) fn paste_delay_before_ms() -> u64 {
    60
}

/// Linux apps pull the pasted text from this app only when they handle the
/// key, so putting the old clipboard back too early pastes the old content.
/// Only fresh installs get the longer wait; stored values stay as they are.
pub(super) fn paste_delay_after_ms() -> u64 {
    if cfg!(target_os = "linux") {
        500
    } else {
        60
    }
}

/// `secs` when it is one of the `offered` values, else `default`.
pub(super) fn offered_or(secs: u32, offered: &[u32], default: u32) -> u32 {
    if offered.contains(&secs) {
        secs
    } else {
        default
    }
}

/// The receipt-sequenced paste is on wherever `paste_tx` has an implementation.
pub(super) fn receipt_paste() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

pub(super) fn typing_helper() -> TypingTool {
    TypingTool::Auto
}

pub(super) fn language_window_secs() -> u32 {
    5
}

pub(super) fn no_gpu_pinned() -> Option<String> {
    None
}

/// Reads the pinned GPU device. Builds on transcribe.cpp 0.1 saved an integer
/// registry index; 0.2 indices only mean something inside one process, so any
/// number is read as "none". A string is kept; anything else is an error.
pub(super) fn lenient_gpu_device<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde_json::Value;
    match Option::<Value>::deserialize(deserializer)? {
        None | Some(Value::Number(_)) => Ok(None),
        Some(Value::String(device)) => Ok(Some(device)),
        Some(_) => Err(de::Error::custom(
            "transcribe GPU device must be a string, integer, or null",
        )),
    }
}

fn part(slot: &str, kind: PartKind) -> PatternPart {
    PatternPart {
        slot: slot.into(),
        kind,
        words: Vec::new(),
    }
}

/// The example patterns a new install starts with.
pub(super) fn spoken_patterns() -> Vec<SpokenPattern> {
    let rule = |name: &str, said: &str, typed: &str, parts: Vec<PatternPart>| SpokenPattern {
        name: name.into(),
        enabled: true,
        said: said.into(),
        typed: typed.into(),
        parts,
        spoken_symbols: false,
        lowercase: false,
        only_when: Vec::new(),
        is_regex: false,
    };
    let file_kinds = [
        "md", "txt", "pdf", "json", "csv", "py", "rs", "js", "ts", "html", "css", "doc", "docx",
        "xls", "xlsx", "png", "jpg", "zip",
    ];
    vec![
        SpokenPattern {
            spoken_symbols: true,
            lowercase: true,
            ..rule(
                "Email Address",
                "{name} at {site}",
                "{name}@{site}",
                vec![
                    part("name", PartKind::Name),
                    part("site", PartKind::WebAddress),
                ],
            )
        },
        SpokenPattern {
            spoken_symbols: true,
            lowercase: true,
            ..rule(
                "Web Address",
                "{site}",
                "{site}",
                vec![part("site", PartKind::WebAddress)],
            )
        },
        SpokenPattern {
            spoken_symbols: true,
            ..rule(
                "Mention",
                "at sign {handle}",
                "@{handle}",
                vec![part("handle", PartKind::Name)],
            )
        },
        SpokenPattern {
            enabled: false,
            ..rule(
                "File Name",
                "{file} dot {kind}",
                "{file}.{kind}",
                vec![
                    part("file", PartKind::OneWord),
                    PatternPart {
                        slot: "kind".into(),
                        kind: PartKind::OneOf,
                        words: file_kinds.iter().map(|w| w.to_string()).collect(),
                    },
                ],
            )
        },
        SpokenPattern {
            enabled: false,
            ..rule(
                "Version Number",
                "version {major} point {minor}",
                "v{major}.{minor}",
                vec![
                    part("major", PartKind::Number),
                    part("minor", PartKind::Number),
                ],
            )
        },
    ]
}
