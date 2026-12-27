//! Characterization tests for the settings module.
//!
//! The expected values live in `fixtures/settings/*.json`, recorded from the
//! first implementation. Set `GW_WRITE_FIXTURES=1` to re-record them (only
//! ever do that on purpose: the fixtures stand in for stores on user disks).

use super::*;
use serde_json::{json, Value};
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Seam: the only place that names internals of the settings module.
// ---------------------------------------------------------------------------

use super::cleanup::{CLEANUP_TIME_LIMITS_SECS, DEFAULT_CLEANUP_TIME_LIMIT_SECS};
use super::dictionary::{
    DEFAULT_UNSURE_ANSWER_SECS, DEFAULT_UNSURE_CARD_LIMIT_SECS, UNSURE_ANSWER_SECS,
    UNSURE_CARD_LIMIT_SECS,
};
use super::migrations::{read_stored, salvage_fields, upgrade_in_place};
use super::providers::{preset_list, ORIGINAL_PROMPT_TEXT};
use super::schema::SCHEMA_VERSION;
use super::store::SETTINGS_STORE_PATH;
use super::updater::{linux_self_update_possible, BundleKind};

fn seam_migrate(settings: &mut AppSettings, stored: &Value) -> bool {
    upgrade_in_place(settings, stored)
}

fn seam_load(stored: &Value) -> (AppSettings, bool) {
    read_stored(stored)
}

fn seam_salvage(stored: &Value) -> AppSettings {
    salvage_fields(stored)
}

fn seam_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn seam_legacy_prompt() -> &'static str {
    ORIGINAL_PROMPT_TEXT
}

fn seam_provider_presets() -> Vec<PostProcessProvider> {
    preset_list()
}

fn seam_self_update(kind: Option<&str>, tools: &[&str]) -> bool {
    let kind = kind.map(|k| match k {
        "appimage" => BundleKind::AppImage,
        "deb" => BundleKind::Deb,
        "rpm" => BundleKind::Rpm,
        _ => BundleKind::Other,
    });
    linux_self_update_possible(kind, |name| tools.contains(&name))
}

// ---------------------------------------------------------------------------
// Fixture plumbing.
// ---------------------------------------------------------------------------

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("settings")
        .join(name)
}

fn check_fixture(name: &str, actual: &Value) {
    let path = fixture_path(name);
    let rendered = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if std::env::var_os("GW_WRITE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, rendered).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing fixture {}: {e}", path.display()));
    let mut expected: Value = serde_json::from_str(&expected).unwrap();
    if !cfg!(target_os = "macos") {
        accept_platform_defaults(&mut expected, actual, &platform_default_differences());
    }
    assert_eq!(
        &expected, actual,
        "fixture {name} differs from the live value"
    );
}

/// A setting whose default on this OS differs from the macOS recording:
/// (field, recorded macOS value, value here).
type PlatformDefault = (String, Value, Value);

/// The fixtures were recorded on macOS, so a store that falls back to a default
/// shows the macOS default there. Diffing this OS's defaults against the
/// recorded macOS defaults lists every field where that differs.
fn platform_default_differences() -> Vec<PlatformDefault> {
    let path = fixture_path("default_settings.macos.json");
    let recorded = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing fixture {}: {e}", path.display()));
    let recorded: Value = serde_json::from_str(&recorded).unwrap();
    let mut out = Vec::new();
    collect_differences(&recorded, &stable_defaults_json(), "", &mut out);
    out
}

fn collect_differences(mac: &Value, here: &Value, field: &str, out: &mut Vec<PlatformDefault>) {
    match (mac, here) {
        (Value::Object(mac), Value::Object(here)) => {
            for (key, mac_value) in mac {
                if let Some(here_value) = here.get(key) {
                    collect_differences(mac_value, here_value, key, out);
                }
            }
        }
        (Value::Array(mac), Value::Array(here)) if mac.len() == here.len() => {
            for (mac_value, here_value) in mac.iter().zip(here) {
                collect_differences(mac_value, here_value, field, out);
            }
        }
        _ if mac != here => out.push((field.to_string(), mac.clone(), here.clone())),
        _ => {}
    }
}

/// Where the fixture holds a field's macOS default and this OS shows its own
/// default for that field, this OS's value is the expected one.
fn accept_platform_defaults(expected: &mut Value, actual: &Value, defaults: &[PlatformDefault]) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            for (key, want) in expected.iter_mut() {
                let Some(got) = actual.get(key) else { continue };
                // pins.json names two of the defaults by short keys.
                let field = match key.as_str() {
                    "paste" => "paste_method",
                    "keyboard" => "keyboard_implementation",
                    other => other,
                };
                let is_default = defaults
                    .iter()
                    .any(|(f, mac, here)| f == field && mac == &*want && here == got);
                if is_default {
                    *want = got.clone();
                } else {
                    accept_platform_defaults(want, got, defaults);
                }
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            for (want, got) in expected.iter_mut().zip(actual) {
                accept_platform_defaults(want, got, defaults);
            }
        }
        _ => {}
    }
}

#[test]
fn platform_defaults_replace_only_recorded_macos_defaults() {
    let mut defaults = Vec::new();
    collect_differences(
        &json!({ "paste_method": "ctrl_v", "reliable_paste": true, "word": "same",
                 "bindings": { "go": { "current_binding": "option_left" } } }),
        &json!({ "paste_method": "shift_insert", "reliable_paste": false, "word": "same",
                 "bindings": { "go": { "current_binding": "ctrl+alt+space" } } }),
        "",
        &mut defaults,
    );
    assert_eq!(defaults.len(), 3);
    let mut expected = json!([
        { "paste_method": "ctrl_v", "reliable_paste": true,
          "bindings": { "go": { "current_binding": "option_left" } } },
        { "pins": { "paste": "ctrl_v" }, "reliable_paste": false },
        { "paste_method": "ctrl_v", "word": "kept" },
    ]);
    let actual = json!([
        { "paste_method": "shift_insert", "reliable_paste": false,
          "bindings": { "go": { "current_binding": "ctrl+alt+space" } } },
        { "pins": { "paste": "shift_insert" }, "reliable_paste": true },
        { "paste_method": "ctrl_v", "word": "changed" },
    ]);
    accept_platform_defaults(&mut expected, &actual, &defaults);
    assert_eq!(
        expected,
        json!([
            { "paste_method": "shift_insert", "reliable_paste": false,
              "bindings": { "go": { "current_binding": "ctrl+alt+space" } } },
            // An explicit `false` that this OS turns `true` is a real difference.
            { "pins": { "paste": "shift_insert" }, "reliable_paste": false },
            { "paste_method": "ctrl_v", "word": "kept" },
        ])
    );
}

/// Values that depend on the machine or the build are replaced by markers.
fn normalize(mut value: Value) -> Value {
    if let Some(map) = value.as_object_mut() {
        let locale = tauri_plugin_os::locale()
            .map(|l| l.replace('_', "-"))
            .unwrap_or_else(|| "en".to_string());
        if map.get("app_language") == Some(&json!(locale)) {
            map.insert("app_language".into(), json!("<locale>"));
        }
        if map.get("whats_new_last_seen_version") == Some(&json!(env!("CARGO_PKG_VERSION"))) {
            map.insert("whats_new_last_seen_version".into(), json!("<pkg-version>"));
        }
    }
    value
}

fn to_json(settings: &AppSettings) -> Value {
    normalize(serde_json::to_value(settings).unwrap())
}

fn stable_defaults_json() -> Value {
    let mut value = serde_json::to_value(get_default_settings()).unwrap();
    // The default script follows the OS language list.
    value["chinese_script"] = json!("<os-script>");
    normalize(value)
}

/// A complete store with the machine-dependent defaults pinned.
fn full_store() -> Value {
    let mut value = serde_json::to_value(get_default_settings()).unwrap();
    value["app_language"] = json!("en");
    value["chinese_script"] = json!("as_transcribed");
    value
}

// ---------------------------------------------------------------------------
// Default value snapshot.
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn default_settings_match_the_recorded_snapshot() {
    check_fixture("default_settings.macos.json", &stable_defaults_json());
}

#[test]
fn default_constructors_agree() {
    assert_eq!(
        serde_json::to_value(AppSettings::default()).unwrap(),
        serde_json::to_value(get_default_settings()).unwrap()
    );
}

#[test]
fn a_clean_current_store_is_left_alone() {
    let (_, updated) = seam_load(&serde_json::to_value(get_default_settings()).unwrap());
    assert!(!updated);
}

// ---------------------------------------------------------------------------
// Load scenarios: stored JSON in, settings JSON and rewrite flag out.
// ---------------------------------------------------------------------------

fn old_style_store() -> Value {
    // The field set of the first release: no schema marker, no dictionary,
    // no cleanup engine, no retention choice, the retired position `none`.
    serde_json::from_str(
        r##"{
        "bindings": {
            "transcribe": {
                "id": "transcribe",
                "name": "Transcribe",
                "description": "Converts your speech into text.",
                "default_binding": "option_left",
                "current_binding": "f13"
            },
            "transcribe_with_post_process": {
                "id": "transcribe_with_post_process",
                "name": "Transcribe with Post-Processing",
                "description": "x",
                "default_binding": "",
                "current_binding": "f14"
            }
        },
        "push_to_talk": true,
        "audio_feedback": false,
        "audio_feedback_volume": 0.5,
        "sound_theme": "chime",
        "start_hidden": true,
        "autostart_enabled": true,
        "update_checks_enabled": true,
        "update_checks_automatic": true,
        "selected_model": "whisper-small",
        "always_on_microphone": true,
        "selected_microphone": "Desk Mic",
        "translate_to_english": true,
        "selected_language": "zh-Hant",
        "app_language": "en",
        "overlay_position": "none",
        "debug_mode": true,
        "log_level": 4,
        "custom_words": ["alpha", "beta"],
        "model_unload_timeout": "min15",
        "word_correction_threshold": 0.3,
        "history_limit": 30,
        "recording_retention_period": "weeks2",
        "paste_method": "shift_insert",
        "clipboard_handling": "copy_to_clipboard",
        "auto_submit": true,
        "auto_submit_key": "cmd_enter",
        "post_process_enabled": true,
        "post_process_provider_id": "groq",
        "post_process_providers": [
            { "id": "groq", "label": "Groq", "base_url": "https://api.groq.com/openai/v1" }
        ],
        "post_process_api_keys": { "groq": "gsk-test" },
        "post_process_models": { "groq": "some-model" },
        "post_process_prompts": [
            { "id": "p1", "name": "Mine", "prompt": "Fix: ${output}" }
        ],
        "post_process_selected_prompt_id": "p1",
        "mute_while_recording": true,
        "append_trailing_space": false,
        "theme": "dark",
        "keyboard_implementation": "tauri",
        "paste_delay_ms": 120,
        "typing_tool": "ydotool",
        "transcribe_accelerator": "gpu",
        "transcribe_gpu_device": 3,
        "vad_enabled": false
    }"##,
    )
    .unwrap()
}

fn with_extra(mut base: Value, extra: Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn without(mut base: Value, keys: &[&str]) -> Value {
    for key in keys {
        base.as_object_mut().unwrap().remove(*key);
    }
    base
}

fn schema_4_store(provider: &str, enabled: bool) -> Value {
    let mut stored = without(full_store(), &["history_retention", "recording_retention"]);
    let map = stored.as_object_mut().unwrap();
    map.insert("history_limit".into(), json!(5));
    map.insert("recording_retention_period".into(), json!("preserve_limit"));
    map.insert("settings_schema_version".into(), json!(4));
    map.insert("post_process_enabled".into(), json!(enabled));
    map.insert("post_process_provider_id".into(), json!(provider));
    map.insert(
        "post_process_providers".into(),
        json!([
            { "id": "openai", "label": "OpenAI", "base_url": "https://api.openai.com/v1" },
            { "id": "custom", "label": "Custom", "base_url": "http://10.0.0.5:8080/v1" }
        ]),
    );
    map.insert(
        "post_process_api_keys".into(),
        json!({ "openai": "sk-test-cloud-key", "custom": "local-key" }),
    );
    map.insert(
        "post_process_models".into(),
        json!({ "openai": "gpt-test", "custom": "my-model" }),
    );
    map.insert(
        "post_process_prompts".into(),
        json!([
            { "id": "mine", "name": "Mine", "prompt": "Tidy this: ${output}" },
            { "id": "default_improve_transcriptions", "name": "Improve", "prompt": seam_legacy_prompt() }
        ]),
    );
    map.insert("post_process_selected_prompt_id".into(), json!("mine"));
    stored
}

fn load_scenarios() -> Vec<(&'static str, Value)> {
    let onboarded = |extra: Value| {
        with_extra(
            json!({ "onboarding_completed": true, "selected_language": "auto", "app_language": "en" }),
            extra,
        )
    };
    vec![
        ("empty_object", json!({})),
        ("old_style_store", old_style_store()),
        (
            "unknown_extra_fields",
            with_extra(
                full_store(),
                json!({ "field_from_the_future": { "nested": true }, "zzz": 1 }),
            ),
        ),
        (
            "unknown_extra_fields_on_old_store",
            with_extra(
                old_style_store(),
                json!({ "ort_accelerator": "auto", "x": [1] }),
            ),
        ),
        ("schema_4_custom_enabled", schema_4_store("custom", true)),
        ("schema_4_openai_enabled", schema_4_store("openai", true)),
        (
            "schema_4_openai_off_no_keys",
            with_extra(
                schema_4_store("openai", false),
                json!({ "post_process_api_keys": {}, "post_process_models": {} }),
            ),
        ),
        (
            "schema_4_custom_blank_model",
            with_extra(
                schema_4_store("custom", false),
                json!({
                    "post_process_selected_prompt_id": "default_improve_transcriptions",
                    "post_process_models": { "custom": "  " },
                    "post_process_api_keys": { "custom": "" }
                }),
            ),
        ),
        (
            "schema_4_history_limit_50",
            with_extra(
                schema_4_store("openai", false),
                json!({ "history_limit": 50 }),
            ),
        ),
        (
            "schema_4_days3",
            with_extra(
                schema_4_store("openai", false),
                json!({ "recording_retention_period": "days3" }),
            ),
        ),
        (
            "schema_5_bad_cleanup_limit",
            with_extra(full_store(), json!({ "cleanup_time_limit_secs": 45 })),
        ),
        (
            "bad_sound_theme_salvaged",
            with_extra(
                full_store(),
                json!({ "sound_theme": "theremin", "selected_model": "kept", "onboarding_completed": true }),
            ),
        ),
        (
            "wrong_types_salvaged",
            with_extra(
                full_store(),
                json!({ "paste_delay_ms": "sixty", "sound_theme": 42, "custom_words": ["w"] }),
            ),
        ),
        (
            "poisoned_bindings_salvaged",
            with_extra(
                full_store(),
                json!({ "bindings": { "transcribe": { "id": 42 } }, "selected_model": "whisper-small" }),
            ),
        ),
        ("not_an_object_string", json!("corrupt")),
        ("not_an_object_null", Value::Null),
        ("not_an_object_array", json!([1, 2, 3])),
        (
            "ghost_edit_binding_dropped",
            with_extra(
                full_store(),
                json!({ "bindings": {
                    "transcribe_with_post_process": {
                        "id": "transcribe_with_post_process", "name": "n", "description": "x",
                        "default_binding": "", "current_binding": "f14"
                    }
                }}),
            ),
        ),
        (
            "retention_upgrade_week",
            with_extra(
                without(full_store(), &["recording_retention"]),
                json!({ "history_retention": "week_1" }),
            ),
        ),
        (
            "retention_kept_when_present",
            with_extra(
                full_store(),
                json!({ "history_retention": "forever", "recording_retention": "off" }),
            ),
        ),
        ("spoken_de", onboarded(json!({ "selected_language": "de" }))),
        ("spoken_en", onboarded(json!({ "selected_language": "en" }))),
        (
            "spoken_zh_hant_intent",
            onboarded(json!({ "selected_language": "zh-Hant" })),
        ),
        (
            "spoken_zh_hans_intent",
            onboarded(json!({ "selected_language": "zh-Hans" })),
        ),
        (
            "spoken_traditional_script",
            onboarded(json!({ "chinese_script": "traditional" })),
        ),
        (
            "spoken_as_transcribed_script",
            onboarded(json!({ "chinese_script": "as_transcribed" })),
        ),
        (
            "spoken_simplified_script",
            onboarded(json!({ "chinese_script": "simplified" })),
        ),
        (
            "spoken_fr_app_de",
            onboarded(json!({ "selected_language": "fr", "app_language": "de" })),
        ),
        (
            "spoken_cantonese_traditional",
            onboarded(json!({ "selected_language": "yue", "chinese_script": "traditional" })),
        ),
        (
            "spoken_already_chosen",
            onboarded(json!({ "selected_language": "de", "spoken_languages": ["ja"] })),
        ),
        (
            "spoken_not_onboarded",
            onboarded(json!({ "onboarding_completed": false, "selected_language": "de" })),
        ),
        (
            "push_to_talk_false",
            json!({ "selected_model": "", "push_to_talk": false }),
        ),
        (
            "push_to_talk_ignored_with_new_key",
            json!({ "selected_model": "", "push_to_talk": true, "shortcut_activation": "hold_or_toggle" }),
        ),
        (
            "overlay_none_to_style_none",
            json!({ "selected_model": "", "overlay_position": "none" }),
        ),
        (
            "overlay_top_to_live",
            json!({ "selected_model": "", "overlay_position": "top", "overlay_style": null }),
        ),
        (
            "overlay_notch_kept",
            with_extra(full_store(), json!({ "overlay_position": "notch" })),
        ),
        (
            "gpu_v1_positive_index",
            json!({ "settings_schema_version": 1, "transcribe_accelerator": "gpu", "transcribe_gpu_device": 2 }),
        ),
        (
            "gpu_current_without_device",
            with_extra(
                full_store(),
                json!({ "transcribe_accelerator": "gpu", "transcribe_gpu_device": null }),
            ),
        ),
        (
            "gpu_current_with_device",
            with_extra(
                full_store(),
                json!({
                    "transcribe_accelerator": "gpu",
                    "transcribe_gpu_device": "[\"vulkan\",\"id\",\"0000:01:00.0\"]"
                }),
            ),
        ),
        (
            "gpu_zero_index_schema_0",
            json!({ "transcribe_accelerator": "gpu", "transcribe_gpu_device": 0 }),
        ),
        (
            "reliable_paste_schema_3",
            json!({ "settings_schema_version": 3, "reliable_paste": false }),
        ),
        (
            "paste_delay_schema_2",
            json!({ "settings_schema_version": 2, "paste_delay_after_ms": 60, "paste_method": "direct" }),
        ),
        (
            "onboarding_from_model",
            json!({ "selected_model": "parakeet" }),
        ),
        (
            "whats_new_present",
            with_extra(
                full_store(),
                json!({ "whats_new_last_seen_version": "0.1.0" }),
            ),
        ),
        (
            "number_format_old_keys_off",
            with_extra(
                full_store(),
                json!({ "number_format": {
                    "money": false, "small_as_words": false, "thousands_separator": false
                } }),
            ),
        ),
        (
            "number_format_old_keys_on",
            with_extra(
                full_store(),
                json!({ "number_format": { "small_as_words": true, "thousands_separator": true } }),
            ),
        ),
        (
            "number_format_new_keys_win_over_old",
            with_extra(
                full_store(),
                json!({ "number_format": {
                    "small_as_words": false, "spell_out_up_to": 10,
                    "thousands_separator": false, "style": "dot_comma",
                    "clock": "twenty_four", "phone_style": "dot",
                    "keep_as_words": ["twenty questions"],
                    "removed_phrases": ["nine to five"],
                    "rules": [{ "said": "nine one one", "typed": "911" }]
                } }),
            ),
        ),
        (
            "chinese_traditional_alias_value",
            with_extra(full_store(), json!({ "chinese_script": "traditional" })),
        ),
        (
            "dictionary_and_asks",
            with_extra(
                full_store(),
                json!({
                    "dictionary_folders": [{ "name": "Names", "words": ["Ada"], "collapsed": true }, { "name": "Bare" }],
                    "word_aliases": [{ "word": "Ghostwriter", "heard": ["gold writer"], "replace": "when_unsure" }, { "word": "X" }],
                    "blocked_swaps": [{ "heard": "a", "word": "b" }],
                    "ask_when_unsure": false,
                    "ask_sensitivity": "more",
                    "close_match_mode": "always",
                    "number_format": { "enabled": false, "money": false },
                    "hf_token": "hf_test_token",
                    "cleanup_server_api_key": "srv-key",
                    "cleanup_custom_models": [{
                        "id": "m", "name": "M", "repo": "o/r", "commit": "c",
                        "file": "f.gguf", "size": 7, "sha256": ""
                    }]
                }),
            ),
        ),
    ]
}

#[test]
fn load_scenarios_match_the_recorded_output() {
    let mut out = serde_json::Map::new();
    for (name, stored) in load_scenarios() {
        let (settings, updated) = seam_load(&stored);
        out.insert(
            name.to_string(),
            json!({ "updated": updated, "settings": to_json(&settings) }),
        );
    }
    check_fixture("load_scenarios.json", &Value::Object(out));
}

#[test]
fn migration_scenarios_match_the_recorded_output() {
    let mut out = serde_json::Map::new();
    for (name, stored) in load_scenarios() {
        let mut settings = serde_json::from_value::<AppSettings>(stored.clone())
            .unwrap_or_else(|_| get_default_settings());
        let updated = seam_migrate(&mut settings, &stored);
        out.insert(
            name.to_string(),
            json!({ "updated": updated, "settings": to_json(&settings) }),
        );
    }
    check_fixture("migration_scenarios.json", &Value::Object(out));
}

#[test]
fn strict_parse_scenarios_match_the_recorded_output() {
    let mut out = serde_json::Map::new();
    for (name, stored) in load_scenarios() {
        let parsed = serde_json::from_value::<AppSettings>(stored);
        let entry = match parsed {
            Ok(settings) => json!({ "ok": to_json(&settings) }),
            Err(_) => json!({ "err": true }),
        };
        out.insert(name.to_string(), entry);
    }
    check_fixture("strict_parse_scenarios.json", &Value::Object(out));
}

#[test]
fn salvage_scenarios_match_the_recorded_output() {
    let mut out = serde_json::Map::new();
    for (name, stored) in load_scenarios() {
        let mut value = to_json(&seam_salvage(&stored));
        // Salvage starts from the defaults, whose script follows the OS.
        if value["chinese_script"]
            == serde_json::to_value(get_default_settings().chinese_script).unwrap()
        {
            value["chinese_script"] = json!("<os-script-or-as-transcribed>");
        }
        out.insert(name.to_string(), value);
    }
    check_fixture("salvage_scenarios.json", &Value::Object(out));
}

#[test]
fn an_empty_object_parses_strictly_with_every_default() {
    let settings: AppSettings = serde_json::from_value(json!({})).unwrap();
    assert!(settings.bindings.is_empty());
    assert_eq!(
        settings.shortcut_activation,
        ShortcutActivation::HoldOrToggle
    );
    assert!(settings.audio_feedback);
    assert!(settings.filler_word_removal_enabled);
    assert_eq!(settings.restart_removal, RestartRemoval::Careful);
    assert!(settings.update_checks_automatic);
    assert!(settings.quote_direct_speech);
    assert!(settings.names_by_context);
    assert!(settings.long_form_chunking);
    assert_eq!(settings.history_retention, HistoryRetention::Month1);
    assert_eq!(settings.recording_retention, HistoryRetention::Last5);
    assert_eq!(settings.settings_schema_version, seam_schema_version());
}

#[test]
fn the_ghost_edit_binding_is_removed_and_defaults_are_merged() {
    let stored = load_scenarios()
        .into_iter()
        .find(|(n, _)| *n == "ghost_edit_binding_dropped")
        .unwrap()
        .1;
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert!(!settings
        .bindings
        .contains_key("transcribe_with_post_process"));
    assert!(settings.bindings.contains_key("transcribe"));
    assert!(settings.bindings.contains_key("cancel"));
}

// ---------------------------------------------------------------------------
// Pure helpers and enum strings.
// ---------------------------------------------------------------------------

fn ser<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn enum_strings_and_helpers_match_the_recorded_output() {
    use HistoryRetention::*;
    let retentions = [
        Off, Last5, Last25, Last100, Last500, Day1, Week1, Weeks2, Month1, Months3, Year1, Forever,
    ];
    let unload = [
        ModelUnloadTimeout::Never,
        ModelUnloadTimeout::Immediately,
        ModelUnloadTimeout::Min2,
        ModelUnloadTimeout::Min5,
        ModelUnloadTimeout::Min10,
        ModelUnloadTimeout::Min15,
        ModelUnloadTimeout::Hour1,
        ModelUnloadTimeout::Sec15,
    ];
    use SoundTheme as S;
    let themes = [
        S::Marimba,
        S::Pop,
        S::Chime,
        S::Ghost,
        S::Wood,
        S::Glass,
        S::Tick,
        S::Custom,
    ];
    let legacy: Vec<Value> = [
        (Some("never"), Some(5)),
        (Some("days3"), None),
        (Some("days_3"), None),
        (Some("weeks2"), None),
        (Some("weeks_2"), None),
        (Some("months3"), None),
        (Some("months_3"), None),
        (Some("preserve_limit"), Some(0)),
        (Some("preserve_limit"), Some(1)),
        (Some("preserve_limit"), Some(5)),
        (Some("preserve_limit"), Some(6)),
        (Some("preserve_limit"), Some(25)),
        (Some("preserve_limit"), Some(26)),
        (Some("preserve_limit"), Some(100)),
        (Some("preserve_limit"), Some(101)),
        (Some("preserve_limit"), Some(500)),
        (Some("preserve_limit"), Some(501)),
        (Some("preserve_limit"), None),
        (None, None),
        (None, Some(0)),
        (Some("something_else"), Some(30)),
    ]
    .into_iter()
    .map(|(p, l)| json!([p, l, ser(HistoryRetention::from_legacy(p, l))]))
    .collect();

    let mut window = Vec::new();
    for secs in [0u32, 1, 2, 5, 30, 31, 9999] {
        let mut s = get_default_settings();
        s.language_detection_window_secs = secs;
        window.push(json!([secs, s.language_detection_window_samples()]));
    }
    let clamps: Vec<Value> = [0u32, 1, 3, 4, 5, 10, 11, 20, 30, 45, 60, 61, 600, u32::MAX]
        .into_iter()
        .map(|v| json!([v, clamp_cleanup_time_limit(v)]))
        .collect();

    let clamp_unsure_values = |clamp: fn(u32) -> u32| -> Vec<Value> {
        [0u32, 1, 2, 3, 4, 5, 10, 15, 20, 30, 45, 60, 61, u32::MAX]
            .into_iter()
            .map(|v| json!([v, clamp(v)]))
            .collect()
    };

    let mut with_prompt = get_default_settings();
    with_prompt.cleanup_prompt = Some("   ".into());
    let blank_prompt_is_default = with_prompt.effective_cleanup_prompt() == DEFAULT_CLEANUP_PROMPT;
    with_prompt.cleanup_prompt = Some("mine".into());
    let own_prompt = with_prompt.effective_cleanup_prompt().to_string();

    let alias_modes = {
        let alias = WordAlias {
            word: "w".into(),
            heard: vec![],
            replace: Some(AliasReplace::Always),
            only_with: Vec::new(),
        };
        ser(alias.replace_for("anything"))
    };

    let mut pins = serde_json::Map::new();
    pins.extend(
        json!({
        "log_level": ([LogLevel::Trace, LogLevel::Debug, LogLevel::Info, LogLevel::Warn, LogLevel::Error].map(ser)),
        "overlay_position": ([OverlayPosition::Top, OverlayPosition::Bottom, OverlayPosition::Notch].map(ser)),
        "overlay_style": ([OverlayStyle::None, OverlayStyle::Minimal, OverlayStyle::Live].map(ser)),
        "model_unload_timeout": unload.map(ser),
        "model_unload_minutes": unload.map(|u| u.to_minutes()),
        "model_unload_seconds": unload.map(|u| u.to_seconds()),
        "paste_method": ([PasteMethod::CtrlV, PasteMethod::Direct, PasteMethod::None, PasteMethod::ShiftInsert, PasteMethod::CtrlShiftV, PasteMethod::ExternalScript].map(ser)),
        "shortcut_activation": ([ShortcutActivation::Toggle, ShortcutActivation::PushToTalk, ShortcutActivation::HoldOrToggle].map(ser)),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "clipboard_handling": ([ClipboardHandling::DontModify, ClipboardHandling::CopyToClipboard].map(ser)),
        "chinese_script": ([ChineseScript::AsTranscribed, ChineseScript::Simplified, ChineseScript::TraditionalTw, ChineseScript::TraditionalHk].map(ser)),
        "auto_submit_key": ([AutoSubmitKey::Enter, AutoSubmitKey::CtrlEnter, AutoSubmitKey::CmdEnter].map(ser)),
        "history_retention": retentions.map(ser),
        "history_keep_count": retentions.map(HistoryRetention::keep_count),
        "history_max_age": retentions.map(HistoryRetention::max_age_secs),
        "history_saves": retentions.map(HistoryRetention::saves_dictations),
        "history_from_legacy": legacy,
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "close_window_action": ([CloseWindowAction::KeepRunning, CloseWindowAction::Quit].map(ser)),
        "keyboard_implementation": ([KeyboardImplementation::Tauri, KeyboardImplementation::NativeKeys, KeyboardImplementation::None].map(ser)),
        "sound_theme": themes.map(ser),
        "sound_paths": themes.map(|t| json!([t.to_start_path(), t.to_stop_path()])),
        "theme": ([Theme::System, Theme::Light, Theme::Dark].map(ser)),
        "typing_tool": ([TypingTool::Auto, TypingTool::Wtype, TypingTool::Kwtype, TypingTool::Dotool, TypingTool::Ydotool, TypingTool::Xdotool].map(ser)),
        "accelerator": ([TranscribeAcceleratorSetting::Auto, TranscribeAcceleratorSetting::Cpu, TranscribeAcceleratorSetting::Gpu].map(ser)),
        "vad_backend": ([VadBackend::Silero, VadBackend::Earshot].map(ser)),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "language_detection": ([LanguageDetectionMode::WhenNeeded, LanguageDetectionMode::Always].map(ser)),
        "close_match": ([CloseMatchMode::Off, CloseMatchMode::WhenUnsure, CloseMatchMode::Always].map(ser)),
        "restart_removal": ([RestartRemoval::Off, RestartRemoval::Careful, RestartRemoval::Thorough].map(ser)),
        "alias_replace": ([AliasReplace::Always, AliasReplace::WhenUnsure].map(ser)),
        "alias_replace_for_explicit": alias_modes,
        "ask_sensitivity": ([AskSensitivity::Less, AskSensitivity::Balanced, AskSensitivity::More].map(ser)),
        "unsure_card_position": ([UnsureCardPosition::ScreenMiddle, UnsureCardPosition::ByRecordingPill, UnsureCardPosition::WhereLeft, UnsureCardPosition::InPlaceOfPill].map(ser)),
        "unsure_answer_secs": UNSURE_ANSWER_SECS,
        "unsure_answer_secs_default": DEFAULT_UNSURE_ANSWER_SECS,
        "unsure_card_limit_secs": UNSURE_CARD_LIMIT_SECS,
        "unsure_card_limit_secs_default": DEFAULT_UNSURE_CARD_LIMIT_SECS,
        "clamp_unsure_answer_secs": clamp_unsure_values(clamp_unsure_answer_secs),
        "clamp_unsure_card_limit_secs": clamp_unsure_values(clamp_unsure_card_limit_secs),
        "cleanup_runs_on": ([CleanupRunsOn::BuiltIn, CleanupRunsOn::OwnServer, CleanupRunsOn::Provider].map(ser)),
        "cleanup_fallback": ([CleanupFallback::TypeUncleaned, CleanupFallback::TypeNothing].map(ser)),
        "power_saving": ([PowerSaving::Auto, PowerSaving::Always, PowerSaving::Off].map(ser)),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "cleanup_power": ([CleanupPower::Any, CleanupPower::PluggedIn, CleanupPower::Battery].map(ser)),
        "api_format": ([PostProcessApiFormat::OpenAi, PostProcessApiFormat::Anthropic].map(ser)),
        "enum_defaults": {
            "unload": ser(ModelUnloadTimeout::default()),
            "activation": ser(ShortcutActivation::default()),
            "clipboard": ser(ClipboardHandling::default()),
            "script": ser(ChineseScript::default()),
            "submit": ser(AutoSubmitKey::default()),
            "close": ser(CloseWindowAction::default()),
            "typing": ser(TypingTool::default()),
            "accel": ser(TranscribeAcceleratorSetting::default()),
            "vad": ser(VadBackend::default()),
            "lang": ser(LanguageDetectionMode::default()),
            "match": ser(CloseMatchMode::default()),
            "restart": ser(RestartRemoval::default()),
            "ask": ser(AskSensitivity::default()),
            "card_position": ser(UnsureCardPosition::default()),
            "runs_on": ser(CleanupRunsOn::default()),
            "fallback": ser(CleanupFallback::default()),
            "saving": ser(PowerSaving::default()),
            "power": ser(CleanupPower::default()),
            "format": ser(PostProcessApiFormat::default()),
            "paste": ser(PasteMethod::default()),
            "keyboard": ser(KeyboardImplementation::default()),
        },
        "number_format_default": ser(NumberFormat::default()),
        "clamp_cleanup_time_limit": clamps,
        "cleanup_time_limits": CLEANUP_TIME_LIMITS_SECS,
        "cleanup_time_limit_default": DEFAULT_CLEANUP_TIME_LIMIT_SECS,
        "detection_window_samples": window,
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "detection_window_bounds": [*LANGUAGE_DETECTION_WINDOW_SECS.start(), *LANGUAGE_DETECTION_WINDOW_SECS.end()],
        "default_cleanup_prompt": DEFAULT_CLEANUP_PROMPT,
        "legacy_default_prompt": seam_legacy_prompt(),
        "blank_prompt_is_default": blank_prompt_is_default,
        "own_prompt": own_prompt,
        "store_path": SETTINGS_STORE_PATH,
        "schema_version": seam_schema_version(),
        "provider_presets": seam_provider_presets().iter().map(ser).collect::<Vec<_>>(),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    pins.extend(
        json!({
        "self_update": [
            seam_self_update(Some("appimage"), &[]),
            seam_self_update(Some("deb"), &["dpkg"]),
            seam_self_update(Some("deb"), &["rpm"]),
            seam_self_update(Some("deb"), &[]),
            seam_self_update(Some("rpm"), &["rpm"]),
            seam_self_update(Some("rpm"), &["dpkg"]),
            seam_self_update(Some("other"), &["dpkg", "rpm"]),
            seam_self_update(None, &["dpkg", "rpm"]),
        ],
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let pins = Value::Object(pins);
    check_fixture("pins.json", &pins);
}

#[test]
fn log_levels_read_numbers_and_any_case_strings() {
    for (n, level) in [
        (1, LogLevel::Trace),
        (2, LogLevel::Debug),
        (3, LogLevel::Info),
        (4, LogLevel::Warn),
        (5, LogLevel::Error),
    ] {
        assert_eq!(serde_json::from_value::<LogLevel>(json!(n)).unwrap(), level);
    }
    for bad in [
        json!(0),
        json!(6),
        json!("loud"),
        json!(-1),
        json!(2.5),
        json!(null),
    ] {
        assert!(serde_json::from_value::<LogLevel>(bad).is_err());
    }
    assert_eq!(
        serde_json::from_value::<LogLevel>(json!("WaRn")).unwrap(),
        LogLevel::Warn
    );
    assert!(matches!(
        tauri_plugin_log::LogLevel::from(LogLevel::Error),
        tauri_plugin_log::LogLevel::Error
    ));
}

#[test]
fn legacy_enum_spellings_still_load() {
    assert_eq!(
        serde_json::from_value::<OverlayPosition>(json!("none")).unwrap(),
        OverlayPosition::Bottom
    );
    assert_eq!(
        serde_json::from_value::<ChineseScript>(json!("traditional")).unwrap(),
        ChineseScript::TraditionalTw
    );
    assert!(serde_json::from_value::<OverlayStyle>(json!("bottom")).is_err());
    assert!(serde_json::from_value::<HistoryRetention>(json!("last5")).is_err());
}

#[test]
fn sound_packs_have_both_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let packs = [
        SoundTheme::Tick,
        SoundTheme::Glass,
        SoundTheme::Wood,
        SoundTheme::Ghost,
        SoundTheme::Chime,
        SoundTheme::Pop,
        SoundTheme::Marimba,
    ];
    for theme in packs {
        for path in [theme.to_stop_path(), theme.to_start_path()] {
            assert!(root.join(&path).is_file(), "{theme:?} {path}");
        }
    }
}

#[test]
fn cleanup_power_and_power_saving_are_optional_in_old_stores() {
    for key in ["cleanup_power", "power_saving"] {
        let mut stored = serde_json::to_value(get_default_settings()).unwrap();
        assert!(stored.as_object_mut().unwrap().remove(key).is_some());
        let old: AppSettings = serde_json::from_value(stored).unwrap();
        assert_eq!(old.cleanup_power, CleanupPower::Any);
        assert_eq!(old.power_saving, PowerSaving::Auto);
    }
}

// ---------------------------------------------------------------------------
// Lookups on AppSettings.
// ---------------------------------------------------------------------------

#[test]
fn binding_and_provider_lookups() {
    let settings = get_default_settings();
    assert_eq!(
        get_stored_binding(&settings, "transcribe").unwrap().id,
        "transcribe"
    );
    assert_eq!(
        get_stored_binding(&settings, "unknown").unwrap_err(),
        "Binding with id 'unknown' not found"
    );
    assert_eq!(
        settings.active_post_process_provider().unwrap().id,
        "openai"
    );
    assert!(settings.post_process_provider("nope").is_none());
    assert_eq!(
        settings.selected_post_process_prompt().unwrap().id,
        "default_improve_transcriptions"
    );
    let mut settings = settings;
    settings.post_process_selected_prompt_id = Some("missing".into());
    assert_eq!(
        settings.selected_post_process_prompt().unwrap().id,
        "default_improve_transcriptions"
    );
    settings.post_process_prompts.clear();
    assert!(settings.selected_post_process_prompt().is_none());
    settings
        .post_process_provider_mut("custom")
        .unwrap()
        .base_url = "http://x".into();
    assert_eq!(
        settings.post_process_provider("custom").unwrap().base_url,
        "http://x"
    );
    assert_eq!(settings.cleanup_time_limit().as_secs(), 10);
    settings.cleanup_time_limit_secs = 7;
    assert_eq!(settings.cleanup_time_limit().as_secs(), 10);
    settings.cleanup_time_limit_secs = 60;
    assert_eq!(settings.cleanup_time_limit().as_secs(), 60);
}

#[test]
fn updater_flag_follows_the_stored_preference() {
    let mut settings = get_default_settings();
    settings.update_checks_enabled = false;
    assert!(!update_checks_effectively_enabled(&settings));
}

// ---------------------------------------------------------------------------
// Secrets, dictionary folders and the newer fields: redaction and round trips.
// ---------------------------------------------------------------------------

#[test]
fn secrets_never_show_in_debug_output() {
    assert_eq!(format!("{:?}", HfToken::default()), "\"\"");
    assert_eq!(
        format!("{:?}", HfToken::new("hf_secret".into())),
        "[REDACTED]"
    );
    assert_eq!(format!("{:?}", ServerApiKey::default()), "\"\"");
    assert_eq!(
        format!("{:?}", ServerApiKey::new("local-secret-key".into())),
        "[REDACTED]"
    );

    let mut settings = get_default_settings();
    settings.hf_token = HfToken::new("hf_secret".into());
    settings.cleanup_server_api_key = ServerApiKey::new("local-secret-key".into());
    settings
        .post_process_api_keys
        .insert("openai".into(), "sk-live-secret".into());
    let debug = format!("{settings:?}");
    for secret in ["hf_secret", "local-secret-key", "sk-live-secret"] {
        assert!(!debug.contains(secret), "{secret} leaked");
    }
    assert!(debug.contains("[REDACTED]"));
}

#[test]
fn secrets_serialize_as_plain_strings_and_round_trip() {
    let mut settings = get_default_settings();
    settings.hf_token = HfToken::new("hf_secret".into());
    settings.cleanup_server_api_key = ServerApiKey::new("srv".into());
    settings
        .post_process_api_keys
        .insert("openai".into(), "sk-1".into());
    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(value["hf_token"], json!("hf_secret"));
    assert_eq!(value["cleanup_server_api_key"], json!("srv"));
    assert_eq!(value["post_process_api_keys"]["openai"], json!("sk-1"));
    let back: AppSettings = serde_json::from_value(value).unwrap();
    assert_eq!(back.hf_token.as_str(), "hf_secret");
    assert_eq!(back.cleanup_server_api_key.as_str(), "srv");
    assert_eq!(back.post_process_api_keys["openai"], "sk-1");
}

fn value_priority(settings: &AppSettings) -> Option<WordPriority> {
    settings.dictionary_folders[0].priority
}

#[test]
fn a_version_that_is_no_number_erases_nothing() {
    for version in [json!("9"), json!(null), json!(9.5), json!(-1)] {
        let stored = json!({ "settings_schema_version": version, "gpu_device": 2 });
        let (settings, _) = super::migrations::read_stored(&stored);
        assert!(settings.history_retention_lost && settings.recording_retention_lost);
        assert_eq!(settings.history_cleanup(), HistoryRetention::Forever);
        assert_eq!(settings.recording_cleanup(), HistoryRetention::Forever);
    }
    // A newer store that lost its version and its History limit.
    for (kept, value) in [
        ("recording_retention", json!("forever")),
        ("cleanup_runs_on", json!("this_device")),
    ] {
        let (settings, _) = super::migrations::read_stored(&json!({ kept: value }));
        assert!(settings.history_retention_lost, "{kept}");
        assert_eq!(settings.history_cleanup(), HistoryRetention::Forever);
    }
    // A store from before versions existed still has its old limits.
    let (settings, _) = super::migrations::read_stored(&json!({ "history_limit": 20 }));
    assert!(!settings.history_retention_lost);
    assert_eq!(settings.history_retention, HistoryRetention::Last25);
}

#[test]
fn update_checks_turn_on_once_and_then_stay_as_chosen() {
    let before_the_feed = json!({ "settings_schema_version": 7, "update_checks_enabled": false });
    let (settings, rewrite) = seam_load(&before_the_feed);
    assert!(rewrite);
    assert!(settings.update_checks_enabled);

    let chosen_off = json!({ "settings_schema_version": 8, "update_checks_enabled": false });
    let (settings, _) = seam_load(&chosen_off);
    assert!(!settings.update_checks_enabled);
}

#[test]
fn learned_rules_on_function_words_are_dropped_once() {
    let stored = json!({
        "settings_schema_version": 8,
        "custom_words": ["Ada"],
        "word_aliases": [
            { "word": "Yeah", "heard": ["I"] },
            { "word": "Ada", "heard": ["the", "aider"] },
            { "word": "Ida", "heard": ["a"] },
            { "word": "Eye", "heard": ["I"] },
        ],
        "dictionary_meta": [
            { "word": "Yeah", "origin": "edits", "added_at": 1 },
            { "word": "Ada", "origin": "ask", "added_at": 2 },
            { "word": "Ida", "origin": "edits", "added_at": 3 },
            { "word": "Eye", "origin": "you", "added_at": 4 },
        ],
        "dictionary_folders": [{ "name": "Learned", "words": ["Yeah", "Ada"] }],
    });
    let (settings, rewrite) = seam_load(&stored);
    assert!(rewrite);
    let words: Vec<&str> = settings
        .word_aliases
        .iter()
        .map(|a| a.word.as_str())
        .collect();
    assert_eq!(words, vec!["Ada", "Eye"], "learned rules left empty go");
    assert_eq!(settings.word_aliases[0].heard, vec!["aider"]);
    assert_eq!(
        settings.word_aliases[1].heard,
        vec!["I"],
        "a typed rule stays"
    );
    assert!(settings
        .dictionary_meta
        .iter()
        .all(|m| m.word != "Yeah" && m.word != "Ida"));
    assert_eq!(settings.dictionary_folders[0].words, vec!["Ada"]);
    assert!(settings.suggested_swaps.is_empty());
}

#[test]
fn a_dictionary_from_before_priorities_loads_unchanged_at_medium() {
    let stored = json!({
        "settings_schema_version": 6,
        "custom_words": ["Postgres", "Siobhan"],
        "word_aliases": [{ "word": "Postgres", "heard": ["Post Grass"], "replace": "always" }],
        "dictionary_folders": [{ "name": "Tech", "words": ["Postgres"], "collapsed": true }],
    });
    let (settings, rewrite) = seam_load(&stored);
    assert!(rewrite, "the schema bump is written back");
    assert_eq!(settings.settings_schema_version, seam_schema_version());
    assert_eq!(settings.custom_words, vec!["Postgres", "Siobhan"]);
    assert_eq!(settings.word_aliases[0].heard, vec!["Post Grass"]);
    assert_eq!(settings.dictionary_folders[0].words, vec!["Postgres"]);
    assert!(settings.dictionary_folders[0].collapsed);
    assert_eq!(settings.dictionary_folders[0].priority, None);
    assert!(settings.dictionary_meta.is_empty());
    for word in ["Postgres", "Siobhan"] {
        assert_eq!(settings.priority_of(word), WordPriority::Medium);
    }
}

#[test]
fn dictionary_folder_icon_round_trips_and_is_omitted_when_unset() {
    let bare: DictionaryFolder = serde_json::from_value(json!({ "name": "Bare" })).unwrap();
    assert_eq!(bare.icon, None);
    assert!(serde_json::to_value(&bare).unwrap().get("icon").is_none());

    let rocket: DictionaryFolder =
        serde_json::from_value(json!({ "name": "Launch", "icon": "🚀" })).unwrap();
    assert_eq!(rocket.icon.as_deref(), Some("🚀"));
    let value = serde_json::to_value(&rocket).unwrap();
    assert_eq!(value["icon"], "🚀");
    assert_eq!(
        serde_json::from_value::<DictionaryFolder>(value).unwrap(),
        rocket
    );
}

#[test]
fn dictionary_cleanup_and_ask_fields_round_trip() {
    let mut settings = get_default_settings();
    settings.dictionary_folders = vec![
        DictionaryFolder {
            name: "Names".into(),
            words: vec!["Ada".into()],
            collapsed: true,
            priority: Some(WordPriority::High),
            icon: None,
        },
        DictionaryFolder {
            name: "Bare".into(),
            words: vec![],
            collapsed: false,
            priority: None,
            icon: None,
        },
    ];
    settings.dictionary_meta = vec![WordMeta {
        word: "Ada".into(),
        priority: Some(WordPriority::Low),
        origin: Some(WordOrigin::Edits),
        added_at: Some(1_700_000_000_000),
    }];
    settings.cleanup_custom_models = vec![crate::cleanup::catalog::CustomCleanupModel {
        id: "m".into(),
        name: "M".into(),
        repo: "o/r".into(),
        commit: "c".into(),
        file: "f.gguf".into(),
        size: 7,
        sha256: String::new(),
    }];
    settings.ask_when_unsure = false;
    settings.ask_sensitivity = AskSensitivity::Less;
    settings.unsure_answer_secs = 60;
    settings.unsure_card_limit_secs = 5;
    settings.unsure_card_position = UnsureCardPosition::WhereLeft;
    settings.unsure_card_spot = Some(CardSpot { x: 12.5, y: 300.0 });
    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(value["ask_sensitivity"], json!("less"));
    assert_eq!(value["ask_when_unsure"], json!(false));
    assert_eq!(value["dictionary_folders"][0]["collapsed"], json!(true));
    assert_eq!(value["dictionary_folders"][0]["priority"], json!("high"));
    assert_eq!(value["dictionary_meta"][0]["origin"], json!("edits"));
    let back: AppSettings = serde_json::from_value(value).unwrap();
    assert_eq!(value_priority(&back), Some(WordPriority::High));
    assert_eq!(back.dictionary_folders, settings.dictionary_folders);
    assert_eq!(back.dictionary_meta, settings.dictionary_meta);
    assert_eq!(back.cleanup_custom_models, settings.cleanup_custom_models);
    assert!(!back.ask_when_unsure);
    assert_eq!(back.ask_sensitivity, AskSensitivity::Less);
    assert_eq!(back.unsure_answer_secs, 60);
    assert_eq!(back.unsure_card_limit_secs, 5);
    assert_eq!(back.unsure_card_position, UnsureCardPosition::WhereLeft);
    assert_eq!(back.unsure_card_spot, Some(CardSpot { x: 12.5, y: 300.0 }));

    let folder: DictionaryFolder = serde_json::from_str(r#"{"name":"Names"}"#).unwrap();
    assert!(folder.words.is_empty() && !folder.collapsed);
    let alias: WordAlias = serde_json::from_str(r#"{"word":"w"}"#).unwrap();
    assert!(alias.heard.is_empty() && alias.replace.is_none());
}

#[test]
fn newer_fields_default_when_missing_from_an_old_store() {
    let mut stored = serde_json::to_value(get_default_settings()).unwrap();
    {
        let map = stored.as_object_mut().unwrap();
        for key in [
            "ask_when_unsure",
            "ask_sensitivity",
            "unsure_answer_secs",
            "unsure_card_limit_secs",
            "unsure_card_position",
            "unsure_card_spot",
            "dictionary_folders",
            "spoken_punctuation",
            "spoken_symbols",
            "custom_marks",
            "spoken_patterns",
            "learn_from_edits",
        ] {
            map.remove(key);
        }
    }
    let old: AppSettings = serde_json::from_value(stored).unwrap();
    assert!(!old.ask_when_unsure);
    assert_eq!(old.ask_sensitivity, AskSensitivity::Balanced);
    assert_eq!(old.unsure_answer_secs, 30);
    assert_eq!(old.unsure_card_limit_secs, 2);
    assert_eq!(old.unsure_card_position, UnsureCardPosition::ScreenMiddle);
    assert_eq!(old.unsure_card_spot, None);
    assert!(old.dictionary_folders.is_empty());
    assert!(old.spoken_punctuation && old.spoken_symbols && old.custom_marks.is_empty());
    assert_eq!(old.spoken_patterns, get_default_settings().spoken_patterns);
    assert!(old.learn_from_edits);
}

#[test]
fn gpu_device_accepts_strings_nulls_and_integers_but_nothing_else() {
    for (input, want) in [
        (json!("abc"), Some("abc".to_string())),
        (json!(null), None),
        (json!(4), None),
        (json!(-1), None),
        (json!(1.5), None),
    ] {
        let s: AppSettings =
            serde_json::from_value(json!({ "transcribe_gpu_device": input })).unwrap();
        assert_eq!(s.transcribe_gpu_device, want);
    }
    for bad in [json!(true), json!([1]), json!({"a": 1})] {
        assert!(
            serde_json::from_value::<AppSettings>(json!({ "transcribe_gpu_device": bad })).is_err()
        );
    }
}

#[test]
fn hex_color_accepts_only_six_digit_hex_and_lowercases_it() {
    for (input, want) in [
        ("#1c1c1e", Some("#1c1c1e")),
        ("#F2F2F7", Some("#f2f2f7")),
        ("#AbCdEf", Some("#abcdef")),
        ("#fff", None),
        ("1c1c1e", None),
        ("#1c1c1", None),
        ("#1c1c1e0", None),
        ("#gggggg", None),
        ("", None),
        ("#", None),
        ("red", None),
        ("#1c1c1\u{e9}", None),
    ] {
        assert_eq!(normalize_hex_color(input).as_deref(), want, "{input}");
    }
}

#[test]
fn overlay_opacity_is_kept_within_forty_to_one_hundred() {
    for (input, want) in [
        (0u8, 40u8),
        (39, 40),
        (40, 40),
        (94, 94),
        (100, 100),
        (101, 100),
        (u8::MAX, 100),
    ] {
        assert_eq!(clamp_overlay_opacity(input), want, "{input}");
    }
}

#[test]
fn a_bad_overlay_look_is_repaired_on_load() {
    let mut stored = serde_json::to_value(get_default_settings()).unwrap();
    stored["overlay_color"] = json!("blue");
    stored["overlay_opacity"] = json!(10);
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.overlay_color, "#1c1c1e");
    assert_eq!(settings.overlay_opacity, 40);

    stored["overlay_color"] = json!("#F2F2F7");
    stored["overlay_opacity"] = json!(60);
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.overlay_color, "#f2f2f7");
    assert_eq!(settings.overlay_opacity, 60);
}

#[test]
fn the_app_icon_color_defaults_to_graphite() {
    let settings: AppSettings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(settings.app_icon_color, "#2c2c2e");
    assert_eq!(DEFAULT_APP_ICON_COLOR, "#2c2c2e");
    assert_eq!(
        get_default_settings().app_icon_color,
        DEFAULT_APP_ICON_COLOR
    );
}

#[test]
fn an_invalid_app_icon_color_is_replaced_on_load() {
    let mut stored = serde_json::to_value(get_default_settings()).unwrap();
    stored["app_icon_color"] = json!("blue");
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.app_icon_color, "#2c2c2e");

    stored["app_icon_color"] = json!("#0A84FF");
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.app_icon_color, "#0a84ff");
}

#[test]
fn the_overlay_look_defaults_when_missing_from_an_old_store() {
    let settings: AppSettings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(settings.overlay_color, "#1c1c1e");
    assert_eq!(settings.overlay_opacity, 94);
}

#[test]
fn silence_timeout_is_kept_within_ten_to_three_hundred_seconds() {
    for (input, want) in [
        (0u32, 10u32),
        (9, 10),
        (10, 10),
        (60, 60),
        (300, 300),
        (301, 300),
        (u32::MAX, 300),
    ] {
        assert_eq!(clamp_silence_timeout_secs(input), want, "{input}");
    }
}

#[test]
fn a_bad_silence_timeout_is_repaired_on_load() {
    let mut stored = serde_json::to_value(get_default_settings()).unwrap();
    stored["silence_timeout_secs"] = json!(2);
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.silence_timeout_secs, 10);

    stored["silence_timeout_secs"] = json!(9000);
    let (settings, updated) = seam_load(&stored);
    assert!(updated);
    assert_eq!(settings.silence_timeout_secs, 300);
}

#[test]
fn the_silence_settings_default_when_missing_from_an_old_store() {
    let settings: AppSettings = serde_json::from_value(json!({})).unwrap();
    assert!(settings.cancel_when_nothing_heard);
    assert!(settings.silence_timeout_enabled);
    assert_eq!(settings.silence_timeout_secs, 60);
}
