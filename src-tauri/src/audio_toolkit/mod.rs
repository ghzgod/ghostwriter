pub mod audio;
pub mod chunking;
pub mod constants;
pub(crate) mod cpu_engine;
pub mod direct_speech;
pub mod given_names;
pub mod lang_id;
pub mod mentions;
pub mod numbers;
pub mod pauses;
pub mod spelling;
pub mod spoken_marks;
pub mod spoken_patterns;
pub mod text;
pub mod utils;
pub mod vad;

pub use audio::{
    decode_audio_blocks, decode_audio_file, list_output_devices, read_wav_samples, save_wav_file,
    CaptureSink, CaptureVad, FeedbackWindow, Heard, TooLong, VadPolicy,
};
pub use direct_speech::quote_direct_speech;
pub use given_names::quote_given_names;
pub use lang_id::detect_output_language;
pub use mentions::quote_mentions;
pub use numbers::{builtin_number_phrases, format_numbers};
pub use pauses::{cap_pauses, cap_pauses_counted, MAX_PAUSE_MS};
pub use spelling::{americanize_spelling, britishize_spelling, spelling_for, Spelling};
pub use spoken_marks::{
    apply_spoken_marks, builtin_marks, clean_builtin_mark_edits, clean_custom_marks, BuiltinMark,
    BuiltinMarks,
};
pub use spoken_patterns::{
    apply_spoken_patterns, clean_spoken_patterns, pattern_problem, test_spoken_pattern,
};
// For examples that run the formatter outside the app.
pub use crate::settings::NumberFormat;
pub use text::{
    align_confidence_rows, align_confidences, apply_close_matches, apply_custom_words,
    apply_names_by_context, apply_term_spelling, apply_word_aliases, apply_word_aliases_placed,
    close_dictionary_guesses, is_everyday_phrase, is_listed_english_word,
    normalize_transcription_output, remove_filler_words, remove_restarts, split_merged_words,
    strip_fragment_period, unsure_word_flags, word_confidences, ChangeKind, NameContext,
    OutputLanguageEvidence, WordChange, WordConfidence, UNSURE_P,
};
pub(crate) use text::{build_match_key, word_spans};
pub use utils::get_cpal_host;
pub use vad::{EarshotVad, SileroVad, SpeechScorer, VoiceActivityDetector};
