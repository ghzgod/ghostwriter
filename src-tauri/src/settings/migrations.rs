//! Turning whatever is on disk into current settings: parse or salvage, run
//! the one-time upgrades, and complete the result.

use super::cleanup::{clamp_cleanup_time_limit, CleanupRunsOn};
use super::dictionary::WordOrigin;
use super::engine::TranscribeAcceleratorSetting;
use super::interface::{
    clamp_overlay_opacity, clamp_silence_timeout_secs, normalize_hex_color, OverlayStyle,
};
use super::output::ChineseScript;
use super::providers::{self, ORIGINAL_PROMPT_TEXT};
use super::retention::HistoryRetention;
use super::schema::{AppSettings, SCHEMA_VERSION};
use super::secrets::ServerApiKey;
use super::shortcuts::{factory_bindings, ShortcutActivation, RETIRED_BINDING_ID};
use crate::unsure::is_trivial_swap;
use log::{debug, warn};
use serde_json::{Map, Value};
use std::collections::hash_map::Entry;

/// Settings that no store without a version stamp ever had.
const VERSIONED_ONLY: [&str; 7] = [
    "history_retention",
    "recording_retention",
    "cleanup_runs_on",
    "cleanup_fallback",
    "dictionary_meta",
    "names_by_context",
    "quote_direct_speech",
];

/// Parses a stored value, upgrades it and tops it up. The flag is true when
/// the result differs from what is on disk and should be written back. The
/// write-back is a plain serialization, so a key the struct no longer has
/// disappears from the file then.
pub(super) fn read_stored(raw: &Value) -> (AppSettings, bool) {
    let (mut settings, mut rewrite) = match serde_json::from_value::<AppSettings>(raw.clone()) {
        Ok(parsed) => (parsed, false),
        Err(problem) => {
            warn!("Failed to parse stored settings ({problem}); salvaging valid fields");
            (salvage_fields(raw), true)
        }
    };

    rewrite |= upgrade_in_place(&mut settings, raw);
    rewrite |= providers::sync_presets(&mut settings);

    // The two keys the retention choice replaced are dropped on the next write.
    rewrite |= ["history_limit", "recording_retention_period"]
        .iter()
        .any(|key| raw.get(*key).is_some());

    // The two number-format switches the spelling limit and the style replaced.
    rewrite |= raw.get("number_format").is_some_and(|stored| {
        ["small_as_words", "thousands_separator"]
            .iter()
            .any(|key| stored.get(*key).is_some())
    });

    for (id, binding) in factory_bindings() {
        if let Entry::Vacant(slot) = settings.bindings.entry(id) {
            debug!("Adding missing binding: {}", slot.key());
            slot.insert(binding);
            rewrite = true;
        }
    }

    (settings, rewrite)
}

/// Builds settings from a value that does not parse as a whole. Each stored
/// key is tried on top of the defaults and kept only if the result still
/// parses, so one unusable value (an enum word from another version, say)
/// costs that field alone.
pub(super) fn salvage_fields(raw: &Value) -> AppSettings {
    let Some(stored) = raw.as_object() else {
        warn!("Stored settings are not a JSON object; falling back to defaults");
        return AppSettings::fresh();
    };

    let mut candidate = match serde_json::to_value(AppSettings::fresh()) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };

    let mut lost: Vec<&str> = Vec::new();
    for (key, value) in stored {
        let displaced = candidate.insert(key.clone(), value.clone());
        let still_parses =
            serde_json::from_value::<AppSettings>(Value::Object(candidate.clone())).is_ok();
        if !still_parses {
            // Only the key name is logged: the value may be a secret.
            warn!("Dropping invalid settings field '{key}', keeping its default");
            match displaced {
                Some(original) => candidate.insert(key.clone(), original),
                None => candidate.remove(key),
            };
            lost.push(key);
        }
    }

    let mut settings = serde_json::from_value::<AppSettings>(Value::Object(candidate))
        .unwrap_or_else(|problem| {
            warn!("Failed to reassemble salvaged settings ({problem}); falling back to defaults");
            lost.extend(["history_retention", "recording_retention"]);
            AppSettings::fresh()
        });
    if lost.contains(&"history_retention") {
        settings.lose_history_retention();
    }
    if lost.contains(&"recording_retention") {
        settings.lose_recording_retention();
    }
    settings
}

/// Runs every one-time upgrade for a store that predates the current layout.
/// `raw` is the file as read, because several upgrades need to know which
/// keys were really absent rather than defaulted. Returns whether anything
/// changed.
pub(super) fn upgrade_in_place(settings: &mut AppSettings, raw: &Value) -> bool {
    let mut run = Upgrade {
        settings,
        raw,
        touched: false,
    };
    run.onboarding_flag();
    run.whats_new_blank();
    run.activation_from_push_to_talk();
    run.backfill_spoken_languages();
    run.english_variant();
    run.script_from_language_intent();
    run.split_traditional();
    run.schema_ladder();
    run.drop_retired_binding();
    run.clamp_cleanup_limit();
    run.retire_generic_gpu();
    run.overlay_style_from_position();
    run.recordings_follow_history();
    run.clamp_overlay_look();
    run.clamp_app_icon_color();
    run.clamp_silence_timeout();
    run.touched
}

/// A numbered schema upgrade: the version that introduced it, and the step.
type UpgradeStep<'s> = (u64, fn(&mut Upgrade<'s>));

struct Upgrade<'a> {
    settings: &'a mut AppSettings,
    raw: &'a Value,
    touched: bool,
}

impl Upgrade<'_> {
    fn absent(&self, key: &str) -> bool {
        self.raw.get(key).is_none()
    }

    fn raw_str(&self, key: &str) -> Option<&str> {
        self.raw.get(key).and_then(Value::as_str)
    }

    /// Anyone with a chosen model has already been through model selection.
    /// Files on disk alone are not enough to skip onboarding.
    fn onboarding_flag(&mut self) {
        if self.absent("onboarding_completed") {
            self.settings.onboarding_completed = !self.settings.selected_model.is_empty();
            self.touched = true;
        }
    }

    /// A store from before the key existed is an upgrade (fresh installs are
    /// stamped with the running version), so blank it and show the notes.
    fn whats_new_blank(&mut self) {
        if self.absent("whats_new_last_seen_version") {
            self.settings.whats_new_last_seen_version.clear();
            self.touched = true;
        }
    }

    /// The retired `push_to_talk` flag maps onto the two original modes so an
    /// upgrade behaves as before; only fresh installs get hold-or-toggle.
    fn activation_from_push_to_talk(&mut self) {
        if !self.absent("shortcut_activation") {
            return;
        }
        if let Some(held) = self.raw.get("push_to_talk").and_then(Value::as_bool) {
            self.settings.shortcut_activation = if held {
                ShortcutActivation::PushToTalk
            } else {
                ShortcutActivation::Toggle
            };
            self.touched = true;
        }
    }

    /// People onboarded before languages were asked get a guess. It always
    /// holds English, so it never forces a language (`effective_language`
    /// only acts on a single one). Must precede the script upgrades, which
    /// read `zh-Hans`/`zh-Hant` and are read in turn.
    fn backfill_spoken_languages(&mut self) {
        if self.settings.onboarding_completed && self.settings.spoken_languages.is_empty() {
            self.settings.spoken_languages = guess_spoken_languages(self.settings, self.raw);
            self.touched = true;
        }
    }

    /// The script used to be picked through `zh-Hans`/`zh-Hant` language
    /// choices. Split that into a language and a script; everyone else keeps
    /// the unconverted output they had.
    fn script_from_language_intent(&mut self) {
        if !self.absent("chinese_script") {
            return;
        }
        let script = match self.settings.selected_language.as_str() {
            "zh-Hans" => ChineseScript::Simplified,
            "zh-Hant" => ChineseScript::TraditionalTw,
            _ => ChineseScript::AsTranscribed,
        };
        self.settings.chinese_script = script;
        if script != ChineseScript::AsTranscribed {
            self.settings.selected_language = "zh".to_owned();
        }
        self.touched = true;
    }

    /// English is picked as English (US) or English (UK), which also decides
    /// the spelling. A plain "en" becomes the one the old American Spelling
    /// switch and the OS point to: switched off, or a British-region English
    /// first among the OS languages, is English (UK).
    fn english_variant(&mut self) {
        let Some(at) = self
            .settings
            .spoken_languages
            .iter()
            .position(|code| code.eq_ignore_ascii_case("en"))
        else {
            return;
        };
        let switched_off =
            self.raw.get("american_spelling").and_then(Value::as_bool) == Some(false);
        let british_os = crate::audio_toolkit::spelling_for(os_languages())
            == crate::audio_toolkit::Spelling::British;
        self.settings.spoken_languages[at] = if switched_off || british_os {
            "en-GB"
        } else {
            "en-US"
        }
        .to_owned();
        self.touched = true;
    }

    /// `traditional` used to take its regional forms from the speech (Hong
    /// Kong's for Cantonese, Taiwan's for Mandarin). Keep Hong Kong's for
    /// Cantonese speakers and for anyone whose first Traditional Chinese OS
    /// language is Hong Kong's or Macau's. Those who dictated both now get one
    /// region's forms for both.
    fn split_traditional(&mut self) {
        if self.raw_str("chinese_script") != Some("traditional") {
            return;
        }
        let speaks_cantonese = self.settings.spoken_languages.iter().any(|l| l == "yue");
        let first_os_region = os_languages()
            .iter()
            .filter_map(|tag| crate::chinese_script::chinese_script_for_locale(tag))
            .find(|script| {
                matches!(
                    script,
                    ChineseScript::TraditionalTw | ChineseScript::TraditionalHk
                )
            });
        let hong_kong = speaks_cantonese || first_os_region == Some(ChineseScript::TraditionalHk);
        self.settings.chinese_script = if hong_kong {
            ChineseScript::TraditionalHk
        } else {
            ChineseScript::TraditionalTw
        };
        self.touched = true;
    }

    /// The version the store was written by. A version that is not a number
    /// tells nothing, and neither does a missing one beside settings that only
    /// versioned stores have. Both count as the current one: an upgrade must
    /// not run twice, and a missing limit is then a lost one.
    fn stored_version(&self) -> u64 {
        match self.raw.get("settings_schema_version") {
            None if !VERSIONED_ONLY.iter().any(|key| self.raw.get(key).is_some()) => 0,
            None => u64::from(SCHEMA_VERSION),
            Some(version) => version.as_u64().unwrap_or(u64::from(SCHEMA_VERSION)),
        }
    }

    /// Numbered upgrades. Each runs for a store older than the version that
    /// introduced it, in order, and the store is then stamped current.
    fn schema_ladder(&mut self) {
        let stored = self.stored_version();
        let ladder: [UpgradeStep<'_>; 9] = [
            (1, Self::v1_positive_gpu_ordinal),
            (2, Self::v2_clear_gpu_device),
            (3, Self::v3_linux_paste_delay),
            (4, Self::v4_receipt_paste),
            (5, Self::v5_cleanup_engines),
            (6, Self::v6_retention_choice),
            (7, Self::v7_dictionary_priorities),
            (8, Self::v8_update_checks_on),
            (9, Self::v9_drop_learned_function_words),
        ];
        for (introduced, apply) in ladder {
            if stored < introduced {
                apply(self);
            }
        }
        if stored < u64::from(SCHEMA_VERSION) {
            self.settings.settings_schema_version = SCHEMA_VERSION;
            self.touched = true;
        }
    }

    /// Before schema 1 the device was a UI ordinal. A positive one was
    /// already ambiguous in 0.1, so it falls back to Auto.
    fn v1_positive_gpu_ordinal(&mut self) {
        let positive = self
            .raw
            .get("transcribe_gpu_device")
            .and_then(Value::as_i64)
            .is_some_and(|index| index > 0);
        if positive {
            self.settings.transcribe_accelerator = TranscribeAcceleratorSetting::Auto;
        }
    }

    /// transcribe.cpp 0.2 made device indices process-local handles; clear
    /// every stored one once.
    fn v2_clear_gpu_device(&mut self) {
        self.settings.transcribe_gpu_device = None;
    }

    /// Linux's clipboard-restore wait went from 60 ms to 500 ms. Someone who
    /// is not pasting through the clipboard never used it, so they get the new
    /// value for when they switch to Shift+Insert. Clipboard users keep theirs.
    fn v3_linux_paste_delay(&mut self) {
        use super::output::PasteMethod;
        if !cfg!(target_os = "linux") {
            return;
        }
        let uses_clipboard = matches!(
            self.settings.paste_method,
            PasteMethod::CtrlV | PasteMethod::CtrlShiftV | PasteMethod::ShiftInsert
        );
        if self.settings.paste_delay_after_ms == 60 && !uses_clipboard {
            self.settings.paste_delay_after_ms = super::defaults::paste_delay_after_ms();
        }
    }

    /// The receipt-sequenced paste became the default. It was a debug switch
    /// before, so a stored `false` is the old default rather than a choice.
    /// Platforms with no implementation stay off.
    fn v4_receipt_paste(&mut self) {
        self.settings.reliable_paste = super::defaults::receipt_paste();
    }

    /// Cleanup gained a built-in engine and an own-server mode next to the
    /// hosted presets. Someone who used a hosted provider keeps it whole (id,
    /// keys, models, prompts, on or off) and runs through provider mode;
    /// everyone else keeps the defaults. A changed prompt is also copied to
    /// `cleanup_prompt` for own-server mode.
    fn v5_cleanup_engines(&mut self) {
        let raw = self.raw;
        let Some(provider) = raw.get("post_process_provider_id").and_then(Value::as_str) else {
            return;
        };
        let model = text_or_empty(raw.get("post_process_models").and_then(|m| m.get(provider)));
        let key_for = |id: &str| -> Option<&str> {
            raw.get("post_process_api_keys")
                .and_then(|keys| keys.get(id))
                .and_then(Value::as_str)
        };
        let key_is_set = key_for(provider).is_some_and(|key| !key.trim().is_empty());
        let model_is_set = !model.trim().is_empty();

        if self.settings.post_process_enabled || key_is_set || model_is_set {
            self.settings.cleanup_runs_on = CleanupRunsOn::Provider;
        }

        if provider == "custom" && model_is_set {
            let url = entry_with_id(raw.get("post_process_providers"), "custom")
                .map(|entry| text_or_empty(entry.get("base_url")))
                .unwrap_or_default();
            let key = key_for("custom").unwrap_or_default().to_owned();
            self.settings.cleanup_server_url = url;
            self.settings.cleanup_server_api_key = ServerApiKey::new(key);
            self.settings.cleanup_server_model = model;
        }

        if let Some(selected) = raw
            .get("post_process_selected_prompt_id")
            .and_then(Value::as_str)
        {
            let prompt = entry_with_id(raw.get("post_process_prompts"), selected)
                .map(|entry| text_or_empty(entry.get("prompt")))
                .unwrap_or_default();
            let customized =
                !prompt.trim().is_empty() && prompt.trim() != ORIGINAL_PROMPT_TEXT.trim();
            if customized {
                self.settings.cleanup_prompt = Some(prompt);
            }
        }
    }

    /// The retention period and the history limit became a single choice.
    fn v6_retention_choice(&mut self) {
        if self.raw.get("history_retention").is_some() {
            return;
        }
        self.settings.history_retention = HistoryRetention::from_legacy(
            self.raw_str("recording_retention_period"),
            self.raw.get("history_limit").and_then(Value::as_u64),
        );
    }

    /// Dictionary words gained a priority, an origin and a date. A store from
    /// before holds none of them, and that is the right answer: a word with no
    /// record is Medium priority of unknown origin, and a folder with no
    /// priority leaves its words at their own. The words, phrases and folders
    /// stay exactly as stored, so there is nothing to rewrite; the version bump
    /// records that the new keys are understood.
    fn v7_dictionary_priorities(&mut self) {}

    /// Updates got a release feed. Before it the switch did nothing and was
    /// hidden, so a stored off was never anyone's choice; it starts on once.
    fn v8_update_checks_on(&mut self) {
        self.settings.update_checks_enabled = true;
    }

    /// Learning once made a rule from two fixes of a function word, so every
    /// "I" after it was written as the word typed over it. A learned entry
    /// loses such phrases, and one left with nothing to catch goes.
    fn v9_drop_learned_function_words(&mut self) {
        let s = &mut *self.settings;
        let learned: Vec<String> = s
            .dictionary_meta
            .iter()
            .filter(|m| matches!(m.origin, Some(WordOrigin::Edits | WordOrigin::Ask)))
            .map(|m| m.word.to_lowercase())
            .collect();
        let is_learned = |word: &str| learned.contains(&word.trim().to_lowercase());
        for alias in s.word_aliases.iter_mut().filter(|a| is_learned(&a.word)) {
            let word = alias.word.clone();
            alias.heard.retain(|h| !is_trivial_swap(h, &word));
        }
        let emptied: Vec<String> = s
            .word_aliases
            .iter()
            .filter(|a| a.heard.is_empty() && is_learned(&a.word))
            .map(|a| a.word.to_lowercase())
            .collect();
        if emptied.is_empty() {
            return;
        }
        let empty = |word: &str| emptied.contains(&word.trim().to_lowercase());
        s.word_aliases
            .retain(|a| !(a.heard.is_empty() && empty(&a.word)));
        // A word the person also typed in stays, with its own folder and date.
        let gone: Vec<String> = emptied
            .iter()
            .filter(|w| !s.custom_words.iter().any(|c| c.eq_ignore_ascii_case(w)))
            .cloned()
            .collect();
        let goes = |word: &str| gone.contains(&word.trim().to_lowercase());
        s.dictionary_meta.retain(|m| !goes(&m.word));
        for folder in &mut s.dictionary_folders {
            folder.words.retain(|w| !goes(w));
        }
    }

    /// The Ghost Edit shortcut is gone and a stored binding for it would keep
    /// registering.
    fn drop_retired_binding(&mut self) {
        if self.settings.bindings.remove(RETIRED_BINDING_ID).is_some() {
            self.touched = true;
        }
    }

    fn clamp_cleanup_limit(&mut self) {
        let allowed = clamp_cleanup_time_limit(self.settings.cleanup_time_limit_secs);
        if allowed != self.settings.cleanup_time_limit_secs {
            self.settings.cleanup_time_limit_secs = allowed;
            self.touched = true;
        }
    }

    /// The generic GPU choice is gone in favor of Auto or an exact device;
    /// fix up stores from builds that briefly offered it.
    fn retire_generic_gpu(&mut self) {
        if self.settings.transcribe_accelerator == TranscribeAcceleratorSetting::Gpu
            && self.settings.transcribe_gpu_device.is_none()
        {
            self.settings.transcribe_accelerator = TranscribeAcceleratorSetting::Auto;
            self.touched = true;
        }
    }

    /// While `overlay_style` is absent: the old position `none` meant hidden
    /// (style None) and any other position meant visible (Live). The position
    /// enum reads `none` as Bottom, so the raw text is consulted.
    fn overlay_style_from_position(&mut self) {
        if !self.absent("overlay_style") {
            return;
        }
        let hidden = self.raw_str("overlay_position") == Some("none");
        self.settings.overlay_style = if hidden {
            OverlayStyle::None
        } else {
            OverlayStyle::Live
        };
        self.touched = true;
    }

    /// A stored Ghost Bar color that is not `#rrggbb` goes back to the
    /// default, a mixed-case one is lowercased, and the opacity is kept in
    /// range.
    fn clamp_overlay_look(&mut self) {
        let color = normalize_hex_color(&self.settings.overlay_color)
            .unwrap_or_else(super::defaults::overlay_color);
        if color != self.settings.overlay_color {
            self.settings.overlay_color = color;
            self.touched = true;
        }
        let opacity = clamp_overlay_opacity(self.settings.overlay_opacity);
        if opacity != self.settings.overlay_opacity {
            self.settings.overlay_opacity = opacity;
            self.touched = true;
        }
    }

    /// A stored app icon color that is not `#rrggbb` goes back to the default,
    /// and a mixed-case one is lowercased.
    fn clamp_app_icon_color(&mut self) {
        let color = normalize_hex_color(&self.settings.app_icon_color)
            .unwrap_or_else(super::defaults::app_icon_color);
        if color != self.settings.app_icon_color {
            self.settings.app_icon_color = color;
            self.touched = true;
        }
    }

    /// A stored silence timeout outside 10 to 300 seconds is pulled into range.
    fn clamp_silence_timeout(&mut self) {
        let secs = clamp_silence_timeout_secs(self.settings.silence_timeout_secs);
        if secs != self.settings.silence_timeout_secs {
            self.settings.silence_timeout_secs = secs;
            self.touched = true;
        }
    }

    /// While `recording_retention` is absent, recordings last as long as
    /// their entry did before the setting existed. Every version of schema 9
    /// writes it, and every one since schema 6 the history limit, so there an
    /// absent one was lost. Older ones wrote the two keys before it: with none
    /// of the three, the limit was lost as well.
    fn recordings_follow_history(&mut self) {
        let stored = self.stored_version();
        let older = ["history_limit", "recording_retention_period"];
        if self.absent("history_retention")
            && (stored >= 6 || older.iter().all(|key| self.absent(key)))
        {
            self.settings.lose_history_retention();
            self.touched = true;
        }
        if self.absent("recording_retention") {
            if stored >= 9 || self.settings.history_retention_lost {
                self.settings.lose_recording_retention();
            } else {
                self.settings.recording_retention = self.settings.history_retention;
            }
            self.touched = true;
        }
    }
}

fn text_or_empty(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn entry_with_id<'a>(list: Option<&'a Value>, id: &str) -> Option<&'a Value> {
    list?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
}

/// Likely spoken languages from the stored settings and the OS, English
/// always included.
fn guess_spoken_languages(settings: &AppSettings, raw: &Value) -> Vec<String> {
    // The stored value matters: a missing key may hold the locale default.
    let script_was_picked = raw
        .get("chinese_script")
        .and_then(Value::as_str)
        .is_some_and(|script| script != "as_transcribed");
    let picked = settings.selected_language.as_str();
    // A script implies Chinese unless the language picked already is.
    let picked_is_chinese = crate::chinese_script::chinese_script_for_locale(picked).is_some();
    let mut tags: Vec<&str> = Vec::new();
    if picked != "auto" {
        tags.push(picked);
    }
    if script_was_picked && !picked_is_chinese {
        tags.push("zh");
    }
    tags.push(settings.app_language.as_str());
    tags.extend(os_languages().iter().map(String::as_str));
    crate::system_languages::suggested_languages(tags)
}

/// The OS's languages. Empty under test so upgrades are repeatable.
fn os_languages() -> &'static [String] {
    if cfg!(test) {
        &[]
    } else {
        crate::system_languages::system_languages()
    }
}
