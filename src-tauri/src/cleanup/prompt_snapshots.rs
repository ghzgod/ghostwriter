//! Ghost Edit prompt snapshots: the text each provider path sends, for each
//! synthetic dictionary, so a change to the "Never change these words" line
//! (or its absence on a path) shows up as a reviewable diff.
//! Goldens: `tests/fixtures/text_matrix/ghost_edit_prompts.txt`;
//! re-record with `GW_WRITE_FIXTURES=1`.

use super::protected_spellings::restore_protected_spellings;
use super::{
    build_system_prompt, native, provider_user_prompt, with_personal_spellings,
    with_protected_words, with_transcript, PROTECTED_WORDS_CAP,
};
use crate::settings::{get_default_settings, WordMeta, WordPriority, DEFAULT_CLEANUP_PROMPT};
use crate::text_matrix_fixtures::{check_golden, dictionaries};

const SAMPLE_PROVIDER_PROMPT: &str = "Fix the transcript.\n\n${output}";
const SAMPLE_RAW: &str = "um so the build is green";

#[test]
fn ghost_edit_prompts_per_path() {
    let mut out = String::from("# Ghost Edit prompts per path. GW_WRITE_FIXTURES=1 re-records.\n");
    for dict in dictionaries() {
        let mut settings = get_default_settings();
        dict.apply(&mut settings);
        let protected = settings.protected_words();
        out.push_str(&format!(
            "\n== {} (High words: {})\n",
            dict.name,
            protected.len()
        ));
        let paths: [(&str, String, bool); 5] = [
            (
                "built-in chat model",
                with_personal_spellings(DEFAULT_CLEANUP_PROMPT.to_string(), &settings),
                true,
            ),
            (
                "own server",
                with_personal_spellings(
                    build_system_prompt(settings.effective_cleanup_prompt()),
                    &settings,
                ),
                true,
            ),
            (
                "provider, structured output (system prompt)",
                with_protected_words(build_system_prompt(SAMPLE_PROVIDER_PROMPT), &settings),
                true,
            ),
            (
                "provider, single prompt (user message)",
                with_transcript(
                    &provider_user_prompt(SAMPLE_PROVIDER_PROMPT, &settings),
                    SAMPLE_RAW,
                ),
                true,
            ),
            // The completion-style built-in model takes the transcript only;
            // the restore step below covers its High words.
            (
                "built-in completion model",
                native::build_prompt(SAMPLE_RAW, None),
                false,
            ),
        ];
        for (name, prompt, names_words) in paths {
            let has_line = prompt.contains("Never change these words:");
            assert_eq!(
                has_line,
                names_words && !protected.is_empty(),
                "{name} / {}: the protected-words line is wrong",
                dict.name
            );
            // The stock prompt is long and has its own tests; show where it sits.
            let shown = prompt.replace(DEFAULT_CLEANUP_PROMPT, "<default cleanup prompt>");
            out.push_str(&format!("-- {name}\n{shown}\n"));
        }
        // After any path: a reply that lowercased every High word is put right.
        let raw = format!("so {} are fine", protected.join(" and "));
        let damaged = raw.to_lowercase().replace('-', " ");
        let restored = restore_protected_spellings(&raw, &damaged, &protected);
        assert_eq!(restored, raw, "{}: restore step", dict.name);
        out.push_str(&format!(
            "-- restore step, every path\nbefore: {damaged}\nafter: {restored}\n"
        ));
    }
    check_golden("ghost_edit_prompts.txt", &out);
}

#[test]
fn the_protected_words_line_is_capped() {
    let mut settings = get_default_settings();
    let count = PROTECTED_WORDS_CAP + 5;
    settings.custom_words = (0..count).map(|i| format!("Word{i}")).collect();
    settings.dictionary_meta = settings
        .custom_words
        .iter()
        .map(|w| WordMeta {
            word: w.clone(),
            priority: Some(WordPriority::High),
            origin: None,
            added_at: None,
        })
        .collect();
    let prompt = with_protected_words("Tidy.".into(), &settings);
    let listed = prompt
        .rsplit_once("Never change these words: ")
        .expect("line present")
        .1
        .split(", ")
        .count();
    assert_eq!(listed, PROTECTED_WORDS_CAP);
}
