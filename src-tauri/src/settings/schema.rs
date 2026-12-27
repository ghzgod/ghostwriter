//! The settings record that is saved to disk and sent to the frontend.
//!
//! Every field name, alias and default here is part of the stored format.
//! A key missing from an old file takes the factory value named in its
//! `#[serde(default = ...)]`, so a partial store always loads.

use super::cleanup::{
    clamp_cleanup_time_limit, load_per_cpu, wait_factor, CleanupFallback, CleanupPower,
    CleanupRunsOn, LLMPrompt, PostProcessProvider, DEFAULT_CLEANUP_PROMPT,
};
use super::dictionary::{
    AskSensitivity, BlockedSwap, BuiltinMarkEdit, CardSpot, CloseMatchMode, CustomMark,
    DictionaryFolder, NumberFormat, RestartRemoval, SpokenPattern, SuggestedSwap,
    UnsureCardPosition, WordAlias, WordMeta,
};
use super::engine::{
    LanguageDetectionMode, ModelUnloadTimeout, TranscribeAcceleratorSetting, VadBackend,
    DETECTION_SAMPLE_RATE, LANGUAGE_DETECTION_WINDOW_SECS,
};
use super::interface::{
    CloseWindowAction, LogLevel, OverlayPosition, OverlayStyle, PowerSaving, SoundTheme, Theme,
};
use super::output::{AutoSubmitKey, ChineseScript, ClipboardHandling, PasteMethod, TypingTool};
use super::retention::HistoryRetention;
use super::secrets::{HfToken, SecretMap, ServerApiKey};
use super::shortcuts::{
    factory_bindings, KeyboardImplementation, ShortcutActivation, ShortcutBinding,
};
use super::{defaults, providers};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::time::Duration;

/// Version of the stored layout. Fresh installs start here; a file without
/// the key counts as version 0 and is upgraded step by step.
pub(super) const SCHEMA_VERSION: u32 = 9;

#[derive(Clone, Debug, Type, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    // ---- bookkeeping and app lifecycle ----
    /// Marker the one-time upgrades key off.
    #[serde(default = "defaults::schema_version")]
    pub settings_schema_version: u32,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default = "defaults::yes")]
    pub show_whats_new_on_update: bool,
    /// The release whose What's New this person has seen. A fresh install
    /// starts at the running version; an upgrade from before the key existed
    /// is blanked by the upgrade step so the current notes show once.
    #[serde(default = "defaults::running_version")]
    pub whats_new_last_seen_version: String,
    #[serde(default = "defaults::no")]
    pub start_hidden: bool,
    #[serde(default = "defaults::no")]
    pub autostart_enabled: bool,
    #[serde(default = "defaults::yes")]
    pub update_checks_enabled: bool,
    /// With update checks allowed: true checks at launch and on a schedule,
    /// false checks only when the user asks.
    #[serde(default = "defaults::yes")]
    pub update_checks_automatic: bool,

    // ---- shortcuts ----
    /// Empty in a partial store; loading fills in any missing default ones.
    #[serde(default)]
    pub bindings: HashMap<String, ShortcutBinding>,
    /// Replaced the old `push_to_talk` flag; stores without it are upgraded
    /// from that flag on load.
    #[serde(default)]
    pub shortcut_activation: ShortcutActivation,
    /// Hold-or-toggle: a press at least this long is push-to-talk, a shorter
    /// one is a tap that keeps recording on.
    #[serde(default = "defaults::hold_threshold_ms")]
    pub hold_threshold_ms: u64,
    #[serde(default)]
    pub keyboard_implementation: KeyboardImplementation,

    // ---- audio devices, feedback sounds and voice detection ----
    #[serde(default = "defaults::no")]
    pub always_on_microphone: bool,
    #[serde(default)]
    pub selected_output_device: Option<String>,
    #[serde(default)]
    pub clamshell_microphone: Option<String>,
    /// Input channel to use on the chosen device; `None` averages them all.
    #[serde(default)]
    pub selected_channel: Option<u16>,
    #[serde(default)]
    pub selected_microphone: Option<String>,
    #[serde(default = "defaults::yes")]
    pub audio_feedback: bool,
    #[serde(default = "defaults::full_volume")]
    pub audio_feedback_volume: f32,
    #[serde(default = "defaults::start_sound")]
    pub sound_theme: SoundTheme,
    #[serde(default)]
    pub mute_while_recording: bool,
    #[serde(default)]
    pub pause_media_while_recording: bool,
    #[serde(default)]
    pub lazy_stream_close: bool,
    /// Experimental, macOS: pull a Bluetooth headset over to this Mac for the
    /// recording so its microphone is not silent while another Apple device
    /// plays through it.
    #[serde(default)]
    pub airpods_mode: bool,
    #[serde(default)]
    pub extra_recording_buffer_ms: u64,
    /// Stopping a dictation that never heard speech cancels it instead of
    /// transcribing silence.
    #[serde(default = "defaults::yes")]
    pub cancel_when_nothing_heard: bool,
    /// Cancels a dictation when no speech is heard for `silence_timeout_secs`
    /// after it starts.
    #[serde(default = "defaults::yes")]
    pub silence_timeout_enabled: bool,
    /// Seconds of no speech before a dictation is cancelled (10 to 300).
    #[serde(default = "defaults::silence_timeout_secs")]
    pub silence_timeout_secs: u32,
    #[serde(default = "defaults::yes")]
    pub vad_enabled: bool,
    /// Experimental detector; Silero stays the stable choice.
    #[serde(default)]
    pub vad_backend: VadBackend,
    /// Cut long audio at pauses and decode it in pieces, for models that get
    /// worse on long input. Separate from `vad_enabled`, which only decides
    /// whether silence is dropped.
    #[serde(default = "defaults::yes")]
    pub long_form_chunking: bool,

    // ---- speech model and language ----
    #[serde(default = "defaults::nothing_selected")]
    pub selected_model: String,
    #[serde(default)]
    pub model_unload_timeout: ModelUnloadTimeout,
    #[serde(default)]
    pub transcribe_accelerator: TranscribeAcceleratorSetting,
    /// Stable transcribe.cpp device selector, taken from the backend's
    /// `device_id` when it has one (its name for backends like Metal) and
    /// never from the process-local registry index.
    #[serde(
        default = "defaults::no_gpu_pinned",
        deserialize_with = "defaults::lenient_gpu_device"
    )]
    pub transcribe_gpu_device: Option<String>,
    #[serde(default = "defaults::no")]
    pub translate_to_english: bool,
    #[serde(default = "defaults::auto_language")]
    pub selected_language: String,
    /// Every language the person dictates in, as codes such as `["en", "zh"]`,
    /// asked during onboarding. Empty before that.
    #[serde(default)]
    pub spoken_languages: Vec<String>,
    #[serde(default)]
    pub language_detection: LanguageDetectionMode,
    /// Seconds of speech the detector listens to (debug). Read it through
    /// [`AppSettings::language_detection_window_samples`], which clamps it.
    #[serde(default = "defaults::language_window_secs")]
    pub language_detection_window_secs: u32,
    #[serde(default = "defaults::ui_language")]
    pub app_language: String,
    /// A fresh install picks this from the OS locale; stored files are
    /// upgraded on load.
    #[serde(default)]
    pub chinese_script: ChineseScript,

    // ---- dictionary, swaps and text clean-up rules ----
    #[serde(default)]
    pub custom_words: Vec<String>,
    /// Phrases that are always rewritten to a dictionary word.
    #[serde(default)]
    pub word_aliases: Vec<WordAlias>,
    /// Optional groups for the dictionary list; display only.
    #[serde(default)]
    pub dictionary_folders: Vec<DictionaryFolder>,
    /// Priority, origin and date of dictionary words, keyed by word.
    #[serde(default)]
    pub dictionary_meta: Vec<WordMeta>,
    /// Whether and when similar-sounding words are swapped for dictionary words.
    #[serde(default)]
    pub close_match_mode: CloseMatchMode,
    /// Lets the words around a name that sounds like an everyday word decide
    /// which one is written (English only).
    #[serde(default = "defaults::yes")]
    pub names_by_context: bool,
    /// Swaps the person reverted; they are not made again.
    #[serde(default)]
    pub blocked_swaps: Vec<BlockedSwap>,
    /// Word fixes from the Ghost Bar waiting for the person to add or dismiss.
    #[serde(default)]
    pub suggested_swaps: Vec<SuggestedSwap>,
    /// Hold the paste and ask what a doubtful word meant. Off until the
    /// person turns it on: it interrupts dictation.
    #[serde(default)]
    pub ask_when_unsure: bool,
    #[serde(default)]
    pub ask_sensitivity: AskSensitivity,
    /// Seconds the question card waits for an answer (10, 20, 30 or 60).
    #[serde(default = "defaults::unsure_answer_secs")]
    pub unsure_answer_secs: u32,
    /// Seconds the card has to appear before the text is typed as heard.
    #[serde(default = "defaults::unsure_card_limit_secs")]
    pub unsure_card_limit_secs: u32,
    /// Where the question card appears.
    #[serde(default)]
    pub unsure_card_position: UnsureCardPosition,
    /// The card's top-left corner, in logical points, where it was left.
    #[serde(default)]
    pub unsure_card_spot: Option<CardSpot>,
    /// Show which words were replaced.
    #[serde(default = "defaults::yes")]
    pub mark_replaced_words: bool,
    /// Small word fixes typed into the recording pill teach the learner.
    #[serde(default = "defaults::yes")]
    pub learn_from_edits: bool,
    #[serde(default)]
    pub number_format: NumberFormat,
    /// Whether spoken punctuation names ("comma", "new line", "quote ...
    /// unquote") become the marks. English only.
    #[serde(default = "defaults::yes")]
    pub spoken_punctuation: bool,
    /// Whether symbol names ("slash", "at sign", "underscore") become the
    /// symbols. English only.
    #[serde(default = "defaults::yes")]
    pub spoken_symbols: bool,
    /// Whether words repeated from someone ("and say, Hey, hold on.") get
    /// quote marks. English only.
    #[serde(default = "defaults::yes")]
    pub quote_direct_speech: bool,
    /// The person's own spoken marks, in any language.
    #[serde(default)]
    pub custom_marks: Vec<CustomMark>,
    /// Edits to the built-in spoken marks.
    #[serde(default)]
    pub builtin_mark_edits: Vec<BuiltinMarkEdit>,
    /// The person's rules that rewrite a spoken shape, in the order they run.
    #[serde(default = "defaults::spoken_patterns")]
    pub spoken_patterns: Vec<SpokenPattern>,
    #[serde(default = "defaults::correction_threshold")]
    pub word_correction_threshold: f64,
    #[serde(default = "defaults::yes")]
    pub filler_word_removal_enabled: bool,
    /// Deletes a phrase the speaker cut off and said again (English only).
    #[serde(default)]
    pub restart_removal: RestartRemoval,
    #[serde(default)]
    pub custom_filler_words: Option<Vec<String>>,

    // ---- delivering the text ----
    #[serde(default)]
    pub paste_method: PasteMethod,
    #[serde(default)]
    pub clipboard_handling: ClipboardHandling,
    #[serde(default = "defaults::no")]
    pub auto_submit: bool,
    #[serde(default)]
    pub auto_submit_key: AutoSubmitKey,
    #[serde(default)]
    pub append_trailing_space: bool,
    #[serde(default = "defaults::paste_delay_before_ms")]
    pub paste_delay_ms: u64,
    #[serde(default = "defaults::paste_delay_after_ms")]
    pub paste_delay_after_ms: u64,
    /// Debug-gated ("beta") paste that restores the clipboard only once the
    /// target app has read the transcript, instead of after a fixed wait (see
    /// `paste_tx`). On where `paste_tx` is implemented (macOS, Windows).
    #[serde(default = "defaults::receipt_paste")]
    pub reliable_paste: bool,
    #[serde(default = "defaults::typing_helper")]
    pub typing_tool: TypingTool,
    #[serde(default)]
    pub external_script_path: Option<String>,

    // ---- history ----
    #[serde(default = "defaults::history_kept")]
    pub history_retention: HistoryRetention,
    /// How long saved recordings last. Only the audio goes when this runs out;
    /// the text entry stays. Off keeps audio in memory only.
    #[serde(default = "defaults::recordings_kept")]
    pub recording_retention: HistoryRetention,
    /// The stored limit could not be read. Until one is chosen nothing new is
    /// saved and nothing saved is erased.
    #[serde(default)]
    pub history_retention_lost: bool,
    #[serde(default)]
    pub recording_retention_lost: bool,

    // ---- AI cleanup ----
    /// Cleanup on or off. When on, the dictation shortcut cleans what you said.
    #[serde(default = "defaults::no")]
    pub post_process_enabled: bool,
    /// Selected preset (`openai`, `anthropic`, `custom`, ...).
    #[serde(default = "defaults::selected_provider")]
    pub post_process_provider_id: String,
    #[serde(default = "providers::preset_list")]
    pub post_process_providers: Vec<PostProcessProvider>,
    /// API key by provider id. Never logged.
    #[serde(default = "providers::empty_key_slots")]
    pub(crate) post_process_api_keys: SecretMap,
    /// Model by provider id.
    #[serde(default = "providers::empty_model_slots")]
    pub post_process_models: HashMap<String, String>,
    #[serde(default)]
    pub post_process_selected_prompt_id: Option<String>,
    #[serde(default = "providers::starter_prompts")]
    pub post_process_prompts: Vec<LLMPrompt>,
    #[serde(default)]
    pub cleanup_runs_on: CleanupRunsOn,
    /// The built-in cleanup model in use; `None` until one is downloaded.
    #[serde(default)]
    pub cleanup_model_id: Option<String>,
    /// Models added from a Hugging Face link.
    #[serde(default)]
    pub cleanup_custom_models: Vec<crate::cleanup::catalog::CustomCleanupModel>,
    /// Base URL of the user's own OpenAI-compatible server; empty until set.
    #[serde(default)]
    pub cleanup_server_model: String,
    #[serde(default)]
    pub cleanup_server_api_key: ServerApiKey,
    #[serde(default)]
    pub cleanup_server_url: String,
    /// `None` means the built-in instruction.
    #[serde(default)]
    pub cleanup_prompt: Option<String>,
    #[serde(default = "defaults::cleanup_time_limit_secs")]
    pub cleanup_time_limit_secs: u32,
    #[serde(default)]
    pub cleanup_fallback: CleanupFallback,
    /// Allows up to twice the time limit while the CPU is busy.
    #[serde(default = "defaults::yes")]
    pub cleanup_dynamic_wait: bool,
    /// Power state the built-in engine runs in; otherwise the transcript is
    /// pasted as spoken. A server or hosted provider ignores it.
    #[serde(default)]
    pub cleanup_power: CleanupPower,
    /// Token for model downloads from Hugging Face.
    #[serde(default)]
    pub hf_token: HfToken,

    // ---- window, overlay, appearance and diagnostics ----
    /// Which overlay to show: none, minimal or live. Streaming does not depend
    /// on it, that follows the model. Derived from the old `overlay_position`
    /// (`none` there meant style None).
    #[serde(default = "defaults::overlay_look")]
    pub overlay_style: OverlayStyle,
    #[serde(default = "defaults::overlay_edge")]
    pub overlay_position: OverlayPosition,
    /// Background color of the Ghost Bar, as lowercase `#rrggbb`. The notch
    /// placement ignores it and stays black.
    #[serde(default = "defaults::overlay_color")]
    pub overlay_color: String,
    /// Color of the app icon (in-app and macOS Dock), as lowercase `#rrggbb`.
    #[serde(default = "defaults::app_icon_color")]
    pub app_icon_color: String,
    /// How opaque the Ghost Bar background is, in percent (40 to 100).
    #[serde(default = "defaults::overlay_opacity")]
    pub overlay_opacity: u8,
    #[serde(default = "defaults::system_theme")]
    pub theme: Theme,
    #[serde(default = "defaults::yes")]
    pub show_tray_icon: bool,
    #[serde(default)]
    pub close_window_action: CloseWindowAction,
    /// When dictation trims its energy use.
    #[serde(default)]
    pub power_saving: PowerSaving,
    #[serde(default = "defaults::no")]
    pub debug_mode: bool,
    #[serde(default = "defaults::log_level")]
    pub log_level: LogLevel,
    #[serde(default)]
    pub experimental_enabled: bool,
}

impl AppSettings {
    /// A fresh install: every factory value, with the platform shortcut
    /// bindings and the OS-derived Chinese script filled in.
    pub(super) fn fresh() -> Self {
        let script_from_os = crate::system_languages::suggested_chinese_script(
            crate::system_languages::system_languages()
                .iter()
                .map(String::as_str),
        );
        Self {
            settings_schema_version: defaults::schema_version(),
            onboarding_completed: false,
            show_whats_new_on_update: true,
            whats_new_last_seen_version: defaults::running_version(),
            start_hidden: false,
            autostart_enabled: false,
            update_checks_enabled: true,
            update_checks_automatic: true,

            bindings: factory_bindings(),
            shortcut_activation: ShortcutActivation::default(),
            hold_threshold_ms: defaults::hold_threshold_ms(),
            keyboard_implementation: KeyboardImplementation::default(),

            always_on_microphone: false,
            selected_microphone: None,
            selected_channel: None,
            clamshell_microphone: None,
            selected_output_device: None,
            audio_feedback: true,
            audio_feedback_volume: defaults::full_volume(),
            sound_theme: defaults::start_sound(),
            mute_while_recording: false,
            pause_media_while_recording: false,
            lazy_stream_close: false,
            airpods_mode: false,
            extra_recording_buffer_ms: 0,
            cancel_when_nothing_heard: true,
            silence_timeout_enabled: true,
            silence_timeout_secs: defaults::silence_timeout_secs(),
            vad_enabled: true,
            vad_backend: VadBackend::default(),
            long_form_chunking: true,

            selected_model: defaults::nothing_selected(),
            model_unload_timeout: ModelUnloadTimeout::default(),
            transcribe_accelerator: TranscribeAcceleratorSetting::default(),
            transcribe_gpu_device: defaults::no_gpu_pinned(),
            translate_to_english: false,
            selected_language: defaults::auto_language(),
            spoken_languages: Vec::new(),
            language_detection: LanguageDetectionMode::default(),
            language_detection_window_secs: defaults::language_window_secs(),
            app_language: defaults::ui_language(),
            chinese_script: script_from_os.unwrap_or_default(),

            custom_words: Vec::new(),
            word_aliases: Vec::new(),
            dictionary_folders: Vec::new(),
            dictionary_meta: Vec::new(),
            close_match_mode: CloseMatchMode::default(),
            names_by_context: true,
            blocked_swaps: Vec::new(),
            suggested_swaps: Vec::new(),
            ask_when_unsure: false,
            ask_sensitivity: AskSensitivity::default(),
            unsure_answer_secs: defaults::unsure_answer_secs(),
            unsure_card_limit_secs: defaults::unsure_card_limit_secs(),
            unsure_card_position: UnsureCardPosition::default(),
            unsure_card_spot: None,
            mark_replaced_words: true,
            learn_from_edits: true,
            number_format: NumberFormat::default(),
            spoken_punctuation: true,
            spoken_symbols: true,
            quote_direct_speech: true,
            custom_marks: Vec::new(),
            builtin_mark_edits: Vec::new(),
            spoken_patterns: defaults::spoken_patterns(),
            word_correction_threshold: defaults::correction_threshold(),
            filler_word_removal_enabled: true,
            restart_removal: RestartRemoval::default(),
            custom_filler_words: None,

            paste_method: PasteMethod::default(),
            clipboard_handling: ClipboardHandling::default(),
            auto_submit: false,
            auto_submit_key: AutoSubmitKey::default(),
            append_trailing_space: true,
            paste_delay_ms: defaults::paste_delay_before_ms(),
            paste_delay_after_ms: defaults::paste_delay_after_ms(),
            reliable_paste: defaults::receipt_paste(),
            typing_tool: defaults::typing_helper(),
            external_script_path: None,

            history_retention: defaults::history_kept(),
            history_retention_lost: false,
            recording_retention_lost: false,
            recording_retention: defaults::recordings_kept(),

            post_process_enabled: false,
            post_process_provider_id: defaults::selected_provider(),
            post_process_providers: providers::preset_list(),
            post_process_api_keys: providers::empty_key_slots(),
            post_process_models: providers::empty_model_slots(),
            post_process_prompts: providers::starter_prompts(),
            post_process_selected_prompt_id: None,
            cleanup_runs_on: CleanupRunsOn::default(),
            cleanup_model_id: None,
            cleanup_custom_models: Vec::new(),
            cleanup_server_url: String::new(),
            cleanup_server_api_key: ServerApiKey::default(),
            cleanup_server_model: String::new(),
            cleanup_prompt: None,
            cleanup_time_limit_secs: defaults::cleanup_time_limit_secs(),
            cleanup_fallback: CleanupFallback::default(),
            cleanup_dynamic_wait: true,
            cleanup_power: CleanupPower::default(),
            hf_token: HfToken::default(),

            overlay_style: defaults::overlay_look(),
            overlay_position: defaults::overlay_edge(),
            overlay_color: defaults::overlay_color(),
            app_icon_color: defaults::app_icon_color(),
            overlay_opacity: defaults::overlay_opacity(),
            theme: defaults::system_theme(),
            show_tray_icon: true,
            close_window_action: CloseWindowAction::default(),
            power_saving: PowerSaving::default(),
            debug_mode: false,
            log_level: defaults::log_level(),
            experimental_enabled: false,
        }
    }

    /// Samples (at 16 kHz) of speech the language detector listens to.
    pub fn language_detection_window_samples(&self) -> usize {
        let secs = self.language_detection_window_secs.clamp(
            *LANGUAGE_DETECTION_WINDOW_SECS.start(),
            *LANGUAGE_DETECTION_WINDOW_SECS.end(),
        );
        secs as usize * DETECTION_SAMPLE_RATE
    }

    pub fn active_post_process_provider(&self) -> Option<&PostProcessProvider> {
        self.post_process_provider(&self.post_process_provider_id)
    }

    pub fn post_process_provider(&self, provider_id: &str) -> Option<&PostProcessProvider> {
        self.post_process_providers
            .iter()
            .find(|candidate| candidate.id == provider_id)
    }

    pub fn post_process_provider_mut(
        &mut self,
        provider_id: &str,
    ) -> Option<&mut PostProcessProvider> {
        self.post_process_providers
            .iter_mut()
            .find(|candidate| candidate.id == provider_id)
    }

    /// The prompt provider cleanup sends: the selected one, else the first.
    pub fn selected_post_process_prompt(&self) -> Option<&LLMPrompt> {
        let chosen = self
            .post_process_selected_prompt_id
            .as_deref()
            .and_then(|wanted| self.post_process_prompts.iter().find(|p| p.id == wanted));
        chosen.or_else(|| self.post_process_prompts.first())
    }

    /// How long one cleanup may take. Always one of the offered limits.
    /// The time limit, stretched by up to 2x while the CPU is busy when
    /// Dynamic Wait is on.
    pub fn effective_cleanup_time_limit(&self) -> Duration {
        let limit = self.cleanup_time_limit();
        if !self.cleanup_dynamic_wait {
            return limit;
        }
        let load = load_per_cpu();
        let factor = load.map_or(1.0, wait_factor);
        let effective = limit.mul_f64(factor);
        log::debug!("Dynamic wait: load per CPU {load:?}, factor {factor:.2}, limit {effective:?}");
        effective
    }

    pub fn cleanup_time_limit(&self) -> Duration {
        Duration::from_secs(clamp_cleanup_time_limit(self.cleanup_time_limit_secs).into())
    }

    /// The instruction cleanup uses: the person's own unless it is blank.
    pub fn effective_cleanup_prompt(&self) -> &str {
        match self.cleanup_prompt.as_deref() {
            Some(own) if !own.trim().is_empty() => own,
            _ => DEFAULT_CLEANUP_PROMPT,
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self::fresh()
    }
}

impl AppSettings {
    /// The history limit is unknown: nothing new is saved, nothing is erased.
    pub(super) fn lose_history_retention(&mut self) {
        self.history_retention = HistoryRetention::Off;
        self.history_retention_lost = true;
    }

    /// [`Self::lose_history_retention`] for recordings.
    pub(super) fn lose_recording_retention(&mut self) {
        self.recording_retention = HistoryRetention::Off;
        self.recording_retention_lost = true;
    }

    /// The limit cleanup applies to entries.
    pub fn history_cleanup(&self) -> HistoryRetention {
        match self.history_retention_lost {
            true => HistoryRetention::Forever,
            false => self.history_retention,
        }
    }

    /// The limit cleanup applies to recordings.
    pub fn recording_cleanup(&self) -> HistoryRetention {
        match self.recording_retention_lost {
            true => HistoryRetention::Forever,
            false => self.recording_retention,
        }
    }

    /// Empties every saved key and token, keeping the provider ids.
    pub(crate) fn blank_secrets(&mut self) {
        self.post_process_api_keys
            .values_mut()
            .for_each(String::clear);
        self.cleanup_server_api_key = ServerApiKey::default();
        self.hf_token = HfToken::default();
    }
}

#[cfg(test)]
mod blank_secrets_tests {
    use super::*;

    #[test]
    fn no_saved_key_or_token_is_left() {
        let mut settings = AppSettings::fresh();
        settings
            .post_process_api_keys
            .insert("custom".into(), "invented-key".into());
        settings.cleanup_server_api_key = ServerApiKey::new("invented-server-key".into());
        settings.hf_token = HfToken::new("invented-token".into());
        settings.blank_secrets();
        let stored = serde_json::to_string(&settings).unwrap();
        assert!(!stored.contains("invented-"), "{stored}");
        assert!(settings.post_process_api_keys.contains_key("custom"));
    }
}
