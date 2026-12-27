//! Persistent user settings.
//!
//! The record lives in [`schema`], each domain's enums and structs sit in a
//! module of their own, [`migrations`] reads old files, and [`store`] talks to
//! disk. Everything callers need is re-exported here, so paths such as
//! `crate::settings::AppSettings` are unchanged.

mod cleanup;
mod defaults;
mod dictionary;
mod dictionary_edit;
mod dictionary_rules;
mod disk;
mod engine;
mod interface;
mod migrations;
mod output;
mod providers;
mod retention;
mod schema;
mod secrets;
mod shortcuts;
mod store;
mod updater;

pub use cleanup::{
    clamp_cleanup_time_limit, CleanupFallback, CleanupPower, CleanupRunsOn, LLMPrompt,
    PostProcessApiFormat, PostProcessProvider, DEFAULT_CLEANUP_PROMPT,
};
#[cfg(test)]
pub use dictionary::PatternPart;
pub use dictionary::{
    clamp_unsure_answer_secs, clamp_unsure_card_limit_secs, AliasReplace, AskSensitivity,
    BlockedSwap, BuiltinMarkEdit, CardSpot, ClockStyle, CloseMatchMode, CustomMark,
    DictionaryFolder, MarkSpacing, NumberFormat, NumberRule, NumberStyle, PartKind, PatternPiece,
    PatternProblem, PatternTest, PhoneStyle, RestartRemoval, SpokenPattern, SuggestedSwap,
    UnsureCardPosition, WordAlias, WordMeta, WordOrigin, WordPriority,
};
pub use dictionary_edit::DictionaryEdit;
pub use dictionary_rules::{new_conflicts, EffectiveDictionary};
pub use engine::{
    LanguageDetectionMode, ModelUnloadTimeout, TranscribeAcceleratorSetting, VadBackend,
    LANGUAGE_DETECTION_WINDOW_SECS,
};
pub use interface::{
    clamp_overlay_opacity, clamp_silence_timeout_secs, normalize_hex_color, CloseWindowAction,
    LogLevel, OverlayPosition, OverlayStyle, PowerSaving, SoundTheme, Theme,
    DEFAULT_APP_ICON_COLOR,
};
pub use output::{AutoSubmitKey, ChineseScript, ClipboardHandling, PasteMethod, TypingTool};
pub use retention::HistoryRetention;
pub use schema::AppSettings;
pub use secrets::{HfToken, ServerApiKey};
pub use shortcuts::{
    binding_keys, double_tap_keys, may_be_unset, KeyboardImplementation, ShortcutActivation,
    ShortcutBinding, PASTE_LAST_ID,
};
pub use store::{
    file_was_lost, flush_settings, get_bindings, get_default_settings, get_recording_retention,
    get_settings, get_stored_binding, keep_settings_read_only, load_or_create_app_settings,
    show_settings_notice, try_update_settings, try_update_settings_saved, update_settings,
    update_settings_saved,
};
pub use updater::{update_checks_effectively_enabled, update_checks_forced_disabled};

/// The example spoken patterns a new install starts with.
pub fn default_spoken_patterns() -> Vec<SpokenPattern> {
    defaults::spoken_patterns()
}

#[cfg(test)]
mod tests;
