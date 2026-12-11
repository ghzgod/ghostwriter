pub mod audio;
pub mod chunking;
pub mod constants;
pub(crate) mod cpu_engine;
pub mod direct_speech;
pub mod lang_id;
pub mod numbers;
pub mod pauses;
pub mod spoken_marks;
pub mod text;
pub mod utils;
pub mod vad;

pub use audio::{
    decode_audio_file, list_output_devices, read_wav_samples, save_wav_file, CaptureSink,
    CaptureVad, FeedbackWindow, Heard, VadPolicy,
};
pub use direct_speech::quote_direct_speech;
pub use lang_id::detect_output_language;
pub use numbers::{builtin_number_phrases, format_numbers};
pub use pauses::{cap_pauses, cap_pauses_counted, MAX_PAUSE_MS};
pub use spoken_marks::{apply_spoken_marks, clean_custom_marks};
// For examples that run the formatter outside the app.
pub use crate::settings::NumberFormat;
pub use text::{
    align_confidence_rows, align_confidences, apply_close_matches, apply_custom_words,
    apply_names_by_context, apply_term_spelling, apply_word_aliases, close_dictionary_guesses,
    is_everyday_phrase, is_listed_english_word, normalize_transcription_output,
    remove_filler_words, remove_restarts, split_merged_words, strip_fragment_period,
    unsure_word_flags, word_confidences, ChangeKind, NameContext, OutputLanguageEvidence,
    WordChange, WordConfidence, UNSURE_P,
};
pub(crate) use text::{build_match_key, word_spans};
pub use utils::get_cpal_host;
pub use vad::{EarshotVad, SileroVad, SpeechScorer, VoiceActivityDetector};
