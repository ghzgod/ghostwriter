//! Ask When Unsure: when the speech model doubts a word and a second signal
//! agrees, the paste is held and the person is asked what they meant. Every
//! answer is kept as evidence, so a phrase they keep confirming is first
//! suggested, then fixed without asking, and finally written into the
//! Dictionary. See `decision.rs` (whether to ask), `learning.rs` (what is
//! learned), `mic.rs` (is the microphone to be trusted), `store.rs` (SQLite).

mod decision;
mod learning;
mod mic;
pub(crate) mod platform;
pub(crate) mod quotes;
pub(crate) mod store;

pub use learning::{
    accept_suggestion, add_suggestion, block_swap, drop_answered_suggestions, is_trivial_swap,
    learned_vocabulary, merge_vocabulary, personal_spellings_line, strip_edge_punctuation,
    take_suggestion, unblock_new_rules,
};

use crate::audio_toolkit::{ChangeKind, WordChange, WordConfidence};
use crate::managers::audio::CurrentInput;
use crate::managers::history::HistoryManager;
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::overlay_edit::{QuoteAdd, QuoteRemove, WordSwap};
use crate::settings::{self, get_settings, update_settings, WordOrigin, WordPriority};
use decision::{DecisionInput, LearnedView, Question};
use learning::{Context, Evidence, LearnStage};
use log::{debug, warn};
use mic::{AudioStats, MicProblem, MicSnapshot};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;
use tokio::sync::oneshot;

pub use mic::measure as measure_recording;

/// The id of the sample question ("Show Sample" in Settings). No answer to it
/// is ever pasted or learned: nothing is pending under this id, and
/// `NEXT_ID` counts up from 1.
/// Below 2^53 so the page's JSON numbers carry it exactly.
pub const SAMPLE_ID: u64 = 1 << 52;
const _: () = assert!(SAMPLE_ID < 1 << 53);
/// Audio kept on each side of the asked words when they are replayed.
pub const REPLAY_PAD_MS: i64 = 150;

/// The question shown to the person. Emitted as the `unsure-question` event.
#[derive(Clone, Debug, Serialize, Deserialize, Type, Event)]
pub struct UnsureQuestion {
    pub id: u64,
    /// The whole text about to be pasted.
    pub text: String,
    /// The asked words, as a char range of `text`.
    pub start: usize,
    pub end: usize,
    pub heard: String,
    pub guesses: Vec<String>,
    pub can_replay: bool,
    /// Index into `guesses` to preselect: a learned meaning that has earned it.
    pub preselected: Option<u32>,
    /// Up to six words of `text` before the asked words.
    pub context_before: String,
    /// Up to six words of `text` after the asked words.
    pub context_after: String,
    /// The microphone is not trusted right now.
    pub mic_untrusted: bool,
    /// How long the card waits for an answer, in ms; the page's bar shows it.
    pub timeout_ms: u32,
}

/// The question "Show Sample" puts on the card.
pub fn sample_question(answer_secs: u32) -> UnsureQuestion {
    UnsureQuestion {
        id: SAMPLE_ID,
        text: "the meeting moved to friday at three".into(),
        start: 21,
        end: 27,
        heard: "friday".into(),
        guesses: vec!["Friday".into(), "fried egg".into()],
        can_replay: false,
        preselected: None,
        context_before: "the meeting moved to".into(),
        context_after: "at three".into(),
        mic_untrusted: false,
        timeout_ms: answer_secs.saturating_mul(1000),
    }
}

/// A question ended with no answer: timed out, a new dictation began, or it
/// was cancelled. Emitted as the `unsure-dismissed` event.
#[derive(Clone, Debug, Serialize, Deserialize, Type, Event)]
pub struct UnsureDismissed {
    pub id: u64,
}

/// What the person answered.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub enum UnsureAnswer {
    /// One of the offered guesses.
    Guess { index: u32 },
    /// Their own words.
    Typed { text: String },
    /// Leave the text as heard.
    Keep,
}

/// One learned pair, for the list in Settings.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct LearnedEntry {
    pub heard: String,
    pub meant: String,
    pub stage: LearnStage,
    pub confirmed: u32,
    pub rejected: u32,
    /// Microphones the pair was confirmed on.
    pub mics: Vec<String>,
    /// Apps the pair was confirmed in.
    pub apps: Vec<String>,
}

enum Reply {
    Answer(UnsureAnswer),
    Dismissed,
}

struct Pending {
    tx: oneshot::Sender<Reply>,
    /// The asked words' audio, held in memory only.
    clip: Option<Arc<Vec<f32>>>,
}

#[derive(Default)]
struct Decode {
    confidences: Vec<WordConfidence>,
    /// (start ms, end ms) per confidence row; only for a single-run decode.
    timings: Option<Vec<(i64, i64)>>,
}

static PENDING: Mutex<Option<HashMap<u64, Pending>>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static LAST_PREVIEW: Mutex<String> = Mutex::new(String::new());
static DECODE: Mutex<Option<Decode>> = Mutex::new(None);
static FRONT_APP: Mutex<String> = Mutex::new(String::new());
/// The app in front when a question card was requested, for the paste to return to.
static ASKED_FROM: Mutex<Option<platform::FrontApp>> = Mutex::new(None);
static MIC_NOTICE: Mutex<Option<(String, MicProblem)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A new dictation is starting: ends any open question as Keep, forgets the
/// last one's preview and decode, and notes the app in front.
pub fn begin_dictation(app: &AppHandle) {
    dismiss_all(app);
    lock(&LAST_PREVIEW).clear();
    *lock(&DECODE) = None;
    *lock(&FRONT_APP) = platform::frontmost_app();
    *lock(&ASKED_FROM) = None;
}

/// After a question: brings the app the person was dictating into back to the
/// front before the paste. Does nothing when no question was asked.
pub fn restore_front_before_paste() {
    let Some(front) = lock(&ASKED_FROM).take() else {
        return;
    };
    if !platform::restore_front_app(&front, Duration::from_millis(500)) {
        warn!(
            "Ask When Unsure: could not bring {} back to the front",
            front.label()
        );
    }
}

/// Ends every open question as Keep (a new dictation, or the cancel shortcut).
pub fn dismiss_all(app: &AppHandle) {
    let open: Vec<(u64, Pending)> = lock(&PENDING)
        .as_mut()
        .map(|m| m.drain().collect())
        .unwrap_or_default();
    for (id, pending) in open {
        let _ = pending.tx.send(Reply::Dismissed);
        let _ = UnsureDismissed { id }.emit(app);
    }
}

/// The text the live preview showed, kept for comparison with the final text.
/// `current` says whether its dictation still runs. It is asked under the lock,
/// so a late preview can't follow the next dictation's fresh start.
pub fn note_preview(committed: &str, tentative: &str, current: impl FnOnce() -> bool) {
    let mut text = lock(&LAST_PREVIEW);
    if !current() {
        return;
    }
    text.clear();
    text.push_str(committed.trim());
    if !tentative.trim().is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(tentative.trim());
    }
}

/// Forgets the previous decode's confidences and timings.
pub fn clear_decode() {
    *lock(&DECODE) = None;
}

/// Keeps the word timings of a single-run decode, one per confidence row.
pub fn stash_timings(timings: Vec<(i64, i64)>) {
    lock(&DECODE).get_or_insert_with(Decode::default).timings = Some(timings);
}

/// Keeps how sure the model was of each word of the decode just finished.
pub fn stash_confidences(confidences: Vec<WordConfidence>) {
    lock(&DECODE)
        .get_or_insert_with(Decode::default)
        .confidences = confidences;
}

/// Each word's timing, in the order [`crate::audio_toolkit::word_confidences`]
/// lists them (words with no letters or digits have no row).
pub fn timings_of(words: &[transcribe_cpp::Word]) -> Vec<(i64, i64)> {
    words
        .iter()
        .filter(|w| !crate::audio_toolkit::build_match_key(&w.text).is_empty())
        .map(|w| (w.t0_ms, w.t1_ms))
        .collect()
}

fn connection(app: &AppHandle) -> Option<rusqlite::Connection> {
    app.try_state::<Arc<HistoryManager>>()?
        .connect()
        .map_err(|e| warn!("Learning database unavailable: {e}"))
        .ok()
}

/// Loads the learned meanings the engine and Ghost Edit draw on. Call once
/// the history database exists.
pub fn init(app: &AppHandle) {
    if let Some(conn) = connection(app) {
        refresh_vocabulary(&conn);
    }
}

/// Ranks learned meanings at Suggest or Auto by score and caches them.
fn refresh_vocabulary(conn: &rusqlite::Connection) {
    let now = now_secs();
    let mut ranked: Vec<(f64, String)> = store::all_pairs(conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| learning::stage_for(&p.evidence, now) != LearnStage::Ask)
        .map(|p| (learning::score(&p.evidence, now), p.meant))
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    learning::set_learned_vocabulary(ranked.into_iter().map(|(_, m)| m).collect());
    quotes::set_rules(store::all_quotes(conn).unwrap_or_default());
}

struct Judgment {
    snapshot: MicSnapshot,
    untrusted: bool,
}

/// Records this dictation on its microphone's profile and says whether to
/// trust the words. Raises or clears the microphone notice.
fn judge_mic(app: &AppHandle, input: Option<CurrentInput>, stats: AudioStats) -> Option<Judgment> {
    let input = input?;
    let id = if input.id_is_stable || input.id.is_empty() {
        input.id.clone()
    } else {
        input.name.clone()
    };
    let id = if id.is_empty() {
        input.name.clone()
    } else {
        id
    };
    let traits = platform::input_traits(&input.id);
    let snapshot = MicSnapshot {
        id: id.clone(),
        name: input.name.clone(),
        transport: traits.transport,
        device_rate_hz: traits
            .nominal_rate_hz
            .or(Some(f64::from(input.device_rate_hz))),
        os_volume: traits.volume,
        stats,
    };
    let conn = connection(app)?;
    let mut profile = store::load_mic(&conn, &id).ok()?;
    let reasons = profile.observe(&snapshot);
    if let Err(e) = store::save_mic(&conn, &id, &profile, now_secs()) {
        warn!("Could not save the microphone profile: {e}");
    }
    debug!(
        "Microphone {:?}: untrusted for {:?}",
        snapshot.name, reasons
    );
    update_mic_notice(app, &snapshot.name, &id, mic::problem(&profile));
    Some(Judgment {
        snapshot,
        untrusted: !reasons.is_empty(),
    })
}

/// Raises the one microphone notice when a problem begins, and clears it when
/// a later dictation is fine. A problem that carries on is not raised again.
fn update_mic_notice(app: &AppHandle, name: &str, id: &str, problem: Option<MicProblem>) {
    let mut shown = lock(&MIC_NOTICE);
    match (problem, shown.as_ref()) {
        (Some(p), Some((shown_id, shown_p))) if shown_id == id && *shown_p == p => {}
        (Some(p), _) => {
            let code = match p {
                MicProblem::TooQuiet => NoticeCode::MicTooQuiet,
                MicProblem::Clipping => NoticeCode::MicClipping,
            };
            notices::raise_without_overlay(
                app,
                Notice::new(code, NoticeSource::Microphone).with_detail(Some(name.to_string())),
            );
            *shown = Some((id.to_string(), p));
        }
        (None, Some((shown_id, _))) if shown_id == id => {
            notices::clear(app, NoticeSource::Microphone);
            *shown = None;
        }
        (None, _) => {}
    }
}

/// What came of the pass: the text to go on with, and the fixes made on the
/// person's behalf.
pub struct Resolved {
    pub text: String,
    pub word_changes: Vec<WordChange>,
}

struct Prepared {
    text: String,
    fixes: Vec<decision::AutoFix>,
    question: Option<Question>,
    mic: Option<MicSnapshot>,
    app_name: String,
}

/// Locates `heard` (normalized words) in the text: the first word index.
fn locate(keys: &[String], heard: &str) -> Option<(usize, usize)> {
    let n = heard.split(' ').count();
    if n == 0 || n > keys.len() {
        return None;
    }
    (0..=keys.len() - n).find_map(|first| {
        let window = &keys[first..first + n];
        (window.iter().all(|k| !k.is_empty()) && window.join(" ") == heard)
            .then_some((first, first + n))
    })
}

/// Pairs whose heard phrase is in `text`, with the stage each has on this
/// dictation.
fn views_for(
    text: &str,
    pairs: &[store::PairRecord],
    now: i64,
    app_name: &str,
    mic_id: &str,
) -> Vec<LearnedView> {
    let spans = crate::audio_toolkit::word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(a, b)| &text[a..b]).collect();
    let keys: Vec<String> = words
        .iter()
        .map(|w| crate::audio_toolkit::build_match_key(w))
        .collect();
    pairs
        .iter()
        .filter_map(|pair| {
            let (first, end) = locate(&keys, &pair.heard)?;
            let ctx = Context {
                app: app_name.to_string(),
                neighbors: learning::neighbor_words(&words, first, end),
            };
            Some(LearnedView {
                heard: pair.heard.clone(),
                meant: pair.meant.clone(),
                stage: learning::effective_stage(&pair.evidence, now, &ctx, mic_id),
                score: learning::score(&pair.evidence, now),
            })
        })
        .collect()
}

/// Everything that needs the database or the CPU, off the async runtime.
fn prepare(
    app: &AppHandle,
    text: String,
    confidences: Vec<WordConfidence>,
    timings_ok: bool,
    judgment: Option<Judgment>,
) -> Prepared {
    let settings = get_settings(app);
    let now = now_secs();
    let app_name = lock(&FRONT_APP).clone();
    let (mic_id, mic_untrusted) = judgment.as_ref().map_or((String::new(), false), |j| {
        (j.snapshot.id.clone(), j.untrusted)
    });
    let pairs = connection(app)
        .and_then(|c| store::all_pairs(&c).ok())
        .unwrap_or_default();
    let views = views_for(&text, &pairs, now, &app_name, &mic_id);
    let blocked: Vec<(String, String)> = settings
        .blocked_swaps
        .iter()
        .map(|b| (b.heard.clone(), b.word.clone()))
        .collect();
    let (text, fixes) = decision::apply_auto(&text, &confidences, &views, &blocked);
    // The text changed under the views: look the rest up again.
    let views = if fixes.is_empty() {
        views
    } else {
        views_for(&text, &pairs, now, &app_name, &mic_id)
    };
    // Guesses are ranked by the dictionary's order, so on a tie the higher
    // priority is offered first, and a Low word is never offered.
    let mut dictionary: Vec<String> = settings
        .custom_words
        .iter()
        .cloned()
        .chain(settings.word_aliases.iter().map(|a| a.word.clone()))
        .filter(|word| settings.priority_of(word) != WordPriority::Low)
        .collect();
    dictionary.sort_by_key(|word| settings.priority_of(word).rank());
    let preview = lock(&LAST_PREVIEW).clone();
    let english = decision::speaks_english(&settings.spoken_languages);
    let misspelled = if english && decision::any_word_may_be_flagged(&text) {
        let language = settings
            .spoken_languages
            .iter()
            .find(|l| decision::speaks_english(std::slice::from_ref(l)))
            .map_or("", String::as_str);
        let found = platform::misspelled_words(app, &text, language);
        match &found {
            Some(set) => log::debug!("spell check: system checker flagged {} words", set.len()),
            None => log::debug!("spell check: no system checker, using the word list"),
        }
        found
    } else {
        None
    };
    let mut question = decision::decide(&DecisionInput {
        text: &text,
        confidences: &confidences,
        preview: &preview,
        sensitivity: settings.ask_sensitivity,
        mic_untrusted,
        learned: &views,
        dictionary: &dictionary,
        english,
        misspelled: misspelled.as_ref(),
    });
    if !timings_ok {
        if let Some(q) = question.as_mut() {
            q.rows = None;
        }
    }
    Prepared {
        text,
        fixes,
        question,
        mic: judgment.map(|j| j.snapshot),
        app_name,
    }
}

/// The one pass between transcription and cleanup. `recording` is the audio
/// the text came from (kept only for replaying the asked words).
pub async fn resolve(
    app: &AppHandle,
    text: String,
    recording: Option<Vec<f32>>,
    stats: AudioStats,
    input: Option<CurrentInput>,
) -> Resolved {
    let unchanged = |text: String| Resolved {
        text,
        word_changes: Vec::new(),
    };
    let decode = lock(&DECODE).take().unwrap_or_default();
    let judged = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || judge_mic(&app, input, stats))
            .await
            .ok()
            .flatten()
    };
    let started = std::time::Instant::now();
    if !get_settings(app).ask_when_unsure || text.trim().is_empty() {
        if crate::decision_trace::enabled() {
            let reason = if text.trim().is_empty() {
                "empty text"
            } else {
                "ask_when_unsure is off"
            };
            crate::decision_trace::record_step(
                "ask_when_unsure",
                false,
                Some(reason.to_string()),
                None,
                Vec::new(),
            );
        }
        return unchanged(text);
    }
    let timings = decode
        .timings
        .filter(|t| t.len() == decode.confidences.len());
    let prepared = {
        let app = app.clone();
        let confidences = decode.confidences.clone();
        let timings_ok = timings.is_some();
        let for_prepare = text.clone();
        match tauri::async_runtime::spawn_blocking(move || {
            prepare(&app, for_prepare, confidences, timings_ok, judged)
        })
        .await
        {
            Ok(p) => p,
            Err(e) => {
                warn!("Ask When Unsure failed: {e}");
                return unchanged(text);
            }
        }
    };
    let mut word_changes: Vec<WordChange> = prepared
        .fixes
        .iter()
        .map(|f| WordChange {
            from: f.from.clone(),
            to: f.to.clone(),
            kind: ChangeKind::Learned,
            at: None,
        })
        .collect();
    let Some(question) = prepared.question else {
        trace_unsure(
            "no doubtful word needed a question",
            started,
            &word_changes,
            None,
        );
        return Resolved {
            text: prepared.text,
            word_changes,
        };
    };

    let clip = question
        .rows
        .zip(timings.as_ref())
        .zip(recording.as_ref())
        .and_then(|(((lo, hi), timings), audio)| {
            let from = (timings.get(lo)?.0 - REPLAY_PAD_MS).max(0) as usize * 16;
            let to = ((timings.get(hi)?.1 + REPLAY_PAD_MS).max(0) as usize * 16).min(audio.len());
            (from < to).then(|| Arc::new(audio[from..to].to_vec()))
        });
    drop(recording);

    let ask_settings = get_settings(app);
    let answer_time = Duration::from_secs(
        settings::clamp_unsure_answer_secs(ask_settings.unsure_answer_secs).into(),
    );
    let card_limit = Duration::from_secs(
        settings::clamp_unsure_card_limit_secs(ask_settings.unsure_card_limit_secs).into(),
    );
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    lock(&PENDING).get_or_insert_with(HashMap::new).insert(
        id,
        Pending {
            tx,
            clip: clip.clone(),
        },
    );
    *lock(&ASKED_FROM) = platform::capture_front_app();
    let (context_before, context_after) = decision::context_around(&prepared.text, &question);
    let _ = UnsureQuestion {
        id,
        text: prepared.text.clone(),
        start: question.start,
        end: question.end,
        heard: question.heard.clone(),
        guesses: question.guesses.iter().map(|g| g.text.clone()).collect(),
        can_replay: clip.is_some(),
        preselected: question.preselected.map(|i| i as u32),
        context_before,
        context_after,
        mic_untrusted: question.signals.mic_untrusted,
        timeout_ms: answer_time.as_millis() as u32,
    }
    .emit(app);

    let asked = std::time::Instant::now();
    debug!(
        "Ask When Unsure: asking, {} guess(es), signals {:?}",
        question.guesses.len(),
        question.signals
    );
    let reply = match wait_for_reply(rx, answer_time, card_limit).await {
        Ok(reply) => reply,
        Err(why) => {
            warn!("Ask When Unsure: {why}; keeping what was heard");
            let still_open = lock(&PENDING)
                .as_mut()
                .is_some_and(|m| m.remove(&id).is_some());
            if still_open {
                let _ = UnsureDismissed { id }.emit(app);
            }
            Reply::Dismissed
        }
    };
    lock(&PENDING).as_mut().map(|m| m.remove(&id));
    debug!(
        "Ask When Unsure: {} after {} ms",
        if matches!(reply, Reply::Answer(_)) {
            "answered"
        } else {
            "dismissed"
        },
        asked.elapsed().as_millis()
    );

    let (answer, answered) = match reply {
        Reply::Answer(a) => (a, true),
        Reply::Dismissed => (UnsureAnswer::Keep, false),
    };
    let meant = chosen_text(&answer, &question);
    let text = match &meant {
        Some(meant) => decision::replace_span(&prepared.text, question.start, question.end, meant),
        None => prepared.text.clone(),
    };
    if answered {
        let app = app.clone();
        let text_for_context = prepared.text.clone();
        let mic = prepared.mic.clone();
        let app_name = prepared.app_name.clone();
        let q = question.clone();
        let meant = meant.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            learn(
                &app,
                &text_for_context,
                &q,
                meant.as_deref(),
                mic.as_ref(),
                &app_name,
            );
        })
        .await;
    }
    word_changes.shrink_to_fit();
    let answer_change = meant
        .as_deref()
        .map(|meant| crate::decision_trace::StepChange::new("UserAnswer", &question.heard, meant));
    trace_unsure(
        &format!(
            "asked with {} guess(es); {}",
            question.guesses.len(),
            if answered { "answered" } else { "dismissed" }
        ),
        started,
        &word_changes,
        answer_change,
    );
    Resolved { text, word_changes }
}

/// Records the Ask When Unsure step in the decision trace.
fn trace_unsure(
    note: &str,
    started: std::time::Instant,
    fixes: &[WordChange],
    answer: Option<crate::decision_trace::StepChange>,
) {
    if !crate::decision_trace::enabled() {
        return;
    }
    let mut changes: Vec<_> = fixes
        .iter()
        .map(crate::decision_trace::StepChange::from_word_change)
        .collect();
    changes.extend(answer);
    crate::decision_trace::record_step(
        "ask_when_unsure",
        true,
        Some(note.to_string()),
        Some(started),
        changes,
    );
}

/// Waits for the person's reply. Gives up at once if the card never got drawn
/// within `card_limit`, and after `answer_time` otherwise. A dismissal drops the
/// sender, which counts as a reply.
async fn wait_for_reply(
    mut rx: oneshot::Receiver<Reply>,
    answer_time: Duration,
    card_limit: Duration,
) -> Result<Reply, &'static str> {
    let started = tokio::time::Instant::now();
    while !crate::unsure_window::is_shown() {
        if started.elapsed() >= card_limit {
            return Err("the question card was not drawn in time");
        }
        match tokio::time::timeout(Duration::from_millis(50), &mut rx).await {
            Ok(Ok(reply)) => return Ok(reply),
            Ok(Err(_)) => return Ok(Reply::Dismissed),
            Err(_) => {}
        }
    }
    match tokio::time::timeout_at(started + answer_time, rx).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(_)) => Ok(Reply::Dismissed),
        Err(_) => Err("no answer in time"),
    }
}

/// The words an answer puts in place of the heard ones, if any.
fn chosen_text(answer: &UnsureAnswer, q: &Question) -> Option<String> {
    let chosen = match answer {
        UnsureAnswer::Guess { index } => q.guesses.get(*index as usize).map(|g| g.text.clone()),
        UnsureAnswer::Typed { text } => Some(text.trim().to_string()),
        UnsureAnswer::Keep => None,
    }?;
    (!chosen.is_empty() && chosen != q.heard).then_some(chosen)
}

/// Files an answer as evidence, promotes what it earned into the Dictionary,
/// and refreshes the vocabulary the engine is given.
fn learn(
    app: &AppHandle,
    text: &str,
    q: &Question,
    meant: Option<&str>,
    mic: Option<&MicSnapshot>,
    app_name: &str,
) {
    let Some(conn) = connection(app) else { return };
    let now = now_secs();
    let spans = crate::audio_toolkit::word_spans(text);
    let words: Vec<&str> = spans.iter().map(|&(a, b)| &text[a..b]).collect();
    let evidence = |confirmed: bool| Evidence {
        at: now,
        confirmed,
        app: app_name.to_string(),
        neighbors: learning::neighbor_words(&words, q.first_word, q.end_word),
        mic_id: mic.map(|m| m.id.clone()).unwrap_or_default(),
        mic_name: mic.map(|m| m.name.clone()).unwrap_or_default(),
    };
    let mut confirmations = 0u32;
    let mut rejections = 0u32;
    for guess in q.guesses.iter().filter(|g| g.learned) {
        if meant
            .is_some_and(|m| learning::strip_edge_punctuation(m).eq_ignore_ascii_case(&guess.text))
        {
            continue;
        }
        if store::record_evidence(&conn, &q.heard, &guess.text, &evidence(false), now).is_ok() {
            rejections += 1;
        }
    }
    // Learn words only: "workaround," is the same answer as "workaround".
    let meant = meant
        .map(learning::strip_edge_punctuation)
        .filter(|m| !learning::is_trivial_swap(&q.heard, m));
    if let Some(meant) = meant {
        if store::record_evidence(&conn, &q.heard, meant, &evidence(true), now).is_ok() {
            confirmations += 1;
        }
        promote_to_dictionary(app, &conn, &q.heard, meant, now, WordOrigin::Ask);
    }
    if let Some(mic) = mic {
        if let Ok(mut profile) = store::load_mic(&conn, &mic.id) {
            profile.confirmations += confirmations;
            profile.rejections += rejections;
            let _ = store::save_mic(&conn, &mic.id, &profile, now);
        }
    }
    refresh_vocabulary(&conn);
}

/// Word fixes the person typed in the recording pill, filed as confirmed
/// evidence like an answer to a question, then promoted and refreshed the
/// same way. `base` is the pill text the swaps' word indices point into. The
/// app in front is the one noted when dictation began; the microphone is left
/// empty (its snapshot is not kept past `resolve`) and its profile untouched.
pub fn learn_from_edit(app: &AppHandle, base: &str, swaps: &[WordSwap]) {
    if swaps.is_empty() || !get_settings(app).learn_from_edits {
        return;
    }
    let Some(conn) = connection(app) else { return };
    let now = now_secs();
    let app_name = lock(&FRONT_APP).clone();
    let spans = crate::audio_toolkit::word_spans(base);
    let words: Vec<&str> = spans.iter().map(|&(a, b)| &base[a..b]).collect();
    // A fix of a function word ("I" typed over), a change of case or a plural
    // ending says nothing worth keeping.
    for swap in swaps
        .iter()
        .filter(|s| !learning::is_trivial_swap(&s.heard, &s.meant))
    {
        let evidence = Evidence {
            at: now,
            confirmed: true,
            app: app_name.clone(),
            neighbors: learning::neighbor_words(&words, swap.first_word, swap.end_word),
            mic_id: String::new(),
            mic_name: String::new(),
        };
        if store::record_evidence(&conn, &swap.heard, &swap.meant, &evidence, now).is_ok() {
            promote_to_dictionary(app, &conn, &swap.heard, &swap.meant, now, WordOrigin::Edits);
        }
    }
    refresh_vocabulary(&conn);
}

/// Quote pairs the person put on words in the pill (or took off, when the
/// pill had put them there), filed as cues. Same gate as [`learn_from_edit`].
/// An add counts for the one-word and the two-word cue; a removal counts
/// against the cue it was read from.
pub fn learn_quotes_from_edit(app: &AppHandle, added: &[QuoteAdd], removed: &[QuoteRemove]) {
    if (added.is_empty() && removed.is_empty()) || !get_settings(app).learn_from_edits {
        return;
    }
    let Some(conn) = connection(app) else { return };
    let now = now_secs();
    for add in added {
        for cue in std::iter::once(&add.cue1).chain(add.cue2.as_ref()) {
            let _ = store::record_quote_confirmed(&conn, cue, add.open, add.close, add.words, now);
        }
    }
    for gone in removed {
        for cue in std::iter::once(&gone.cue1).chain(gone.cue2.as_ref()) {
            let _ =
                store::record_quote_rejected(&conn, cue, gone.open, gone.close, gone.words, now);
        }
    }
    refresh_vocabulary(&conn);
}

/// A pair that reached Auto, or that the person chose twice, becomes a
/// "misheard as" phrase in the Dictionary, so it is fixed at the source. One
/// learned from edits only becomes a suggestion: an edit can be a slip, so
/// the person adds it to the Dictionary or dismisses it.
fn promote_to_dictionary(
    app: &AppHandle,
    conn: &rusqlite::Connection,
    heard: &str,
    meant: &str,
    now: i64,
    origin: WordOrigin,
) {
    let Ok(pairs) = store::pairs_for(conn, heard) else {
        return;
    };
    let Some(pair) = pairs.iter().find(|p| p.meant.eq_ignore_ascii_case(meant)) else {
        return;
    };
    let chosen = pair.evidence.iter().filter(|e| e.confirmed).count();
    if learning::stage_for(&pair.evidence, now) == LearnStage::Auto
        || chosen >= learning::DICTIONARY_AFTER_CONFIRMED
    {
        let changed = update_settings(app, |settings| {
            if origin == WordOrigin::Edits {
                learning::add_suggestion(settings, heard, meant)
            } else {
                learning::add_dictionary_alias(settings, heard, meant, origin)
            }
        });
        if changed {
            let _ = tauri::Emitter::emit(
                app,
                "settings-changed",
                serde_json::json!({ "setting": "word_aliases" }),
            );
        }
    }
}

/// The person undid a swap in History. If it was a learned pair, that counts
/// against it, which demotes it.
pub fn note_undo(conn: &rusqlite::Connection, from: &str, to: &str) {
    let now = now_secs();
    let known = store::pairs_for(conn, from)
        .map(|pairs| {
            pairs
                .iter()
                .any(|p| p.meant.eq_ignore_ascii_case(to.trim()))
        })
        .unwrap_or(false);
    if !known {
        return;
    }
    let rejection = Evidence {
        at: now,
        confirmed: false,
        app: String::new(),
        neighbors: Vec::new(),
        mic_id: String::new(),
        mic_name: String::new(),
    };
    if store::record_evidence(conn, from, to, &rejection, now).is_ok() {
        refresh_vocabulary(conn);
    }
}

/// The person's answer to an open question.
#[tauri::command]
#[specta::specta]
pub fn answer_unsure(id: u64, answer: UnsureAnswer) {
    // The sample card only shows where the card sits; its answer does nothing.
    if id == SAMPLE_ID {
        return;
    }
    // A question that already timed out or was dismissed has nothing to answer.
    let pending = lock(&PENDING).as_mut().and_then(|m| m.remove(&id));
    if let Some(pending) = pending {
        let _ = pending.tx.send(Reply::Answer(answer));
    }
}

/// Plays the asked words' audio (with a little either side), from memory.
/// Returns the clip's length in ms, or `None` when there is no audio.
#[tauri::command]
#[specta::specta]
pub async fn replay_unsure_clip(app: AppHandle, id: u64) -> Option<u32> {
    let clip = lock(&PENDING)
        .as_ref()
        .and_then(|m| m.get(&id))
        .and_then(|p| p.clip.clone())?;
    let ms = (clip.len() as u64 * 1000
        / crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE as u64) as u32;
    let played = tauri::async_runtime::spawn_blocking(move || {
        crate::audio_feedback::play_clip_blocking(&app, clip.as_ref().clone())
    })
    .await;
    match played {
        Ok(Ok(())) => Some(ms),
        Ok(Err(e)) => {
            warn!("Could not replay the clip: {e}");
            None
        }
        Err(e) => {
            warn!("Replay task failed: {e}");
            None
        }
    }
}

/// Every learned pair, strongest stage first. A failed read is an error, so
/// the page doesn't take it for nothing learned.
#[tauri::command]
#[specta::specta]
pub fn get_learned_entries(app: AppHandle) -> Result<Vec<LearnedEntry>, String> {
    let conn = connection(&app).ok_or_else(|| "Learning database unavailable".to_string())?;
    let now = now_secs();
    let mut entries: Vec<LearnedEntry> = store::all_pairs(&conn)
        .map_err(|e| {
            warn!("Could not read the learned pairs: {e}");
            e.to_string()
        })?
        .into_iter()
        // Pairs an older version learned before it knew better.
        .filter(|p| !learning::is_trivial_swap(&p.heard, &p.meant))
        .map(|p| {
            let confirmed_rows = p.evidence.iter().filter(|e| e.confirmed);
            let mut mics: Vec<String> = Vec::new();
            let mut apps: Vec<String> = Vec::new();
            for e in confirmed_rows.clone() {
                let mic = if e.mic_name.is_empty() {
                    &e.mic_id
                } else {
                    &e.mic_name
                };
                if !mic.is_empty() && !mics.contains(mic) {
                    mics.push(mic.clone());
                }
                if !e.app.is_empty() && !apps.contains(&e.app) {
                    apps.push(e.app.clone());
                }
            }
            LearnedEntry {
                stage: learning::stage_for(&p.evidence, now),
                confirmed: confirmed_rows.count() as u32,
                rejected: p.evidence.iter().filter(|e| !e.confirmed).count() as u32,
                heard: p.heard,
                meant: p.meant,
                mics,
                apps,
            }
        })
        .collect();
    let rank = |s: LearnStage| match s {
        LearnStage::Auto => 0,
        LearnStage::Suggest => 1,
        LearnStage::Ask => 2,
    };
    entries.sort_by_key(|e| (rank(e.stage), std::cmp::Reverse(e.confirmed)));
    Ok(entries)
}

/// Forgets a learned pair and everything it was learned from. A failure is
/// reported so the page can try again.
#[tauri::command]
#[specta::specta]
pub fn forget_learned(app: AppHandle, heard: String, meant: String) -> Result<(), String> {
    let conn = connection(&app).ok_or_else(|| "Learning database unavailable".to_string())?;
    let forgotten = store::forget(&conn, &heard, &meant);
    refresh_vocabulary(&conn);
    // A suggestion made from the same corrections would bring it back.
    let waiting = |swap: &crate::settings::SuggestedSwap| {
        learning::same_swap((&swap.heard, &swap.word), (&heard, &meant))
    };
    if forgotten.is_ok()
        && crate::settings::get_settings(&app)
            .suggested_swaps
            .iter()
            .any(waiting)
    {
        crate::settings::update_settings(&app, |settings| {
            take_suggestion(settings, &heard, &meant)
        });
        let _ = tauri::Emitter::emit(
            &app,
            "settings-changed",
            serde_json::json!({ "setting": "suggested_swaps" }),
        );
    }
    forgotten.map(|_| ()).map_err(|e| {
        warn!("Could not forget a learned pair: {e}");
        e.to_string()
    })
}

#[cfg(test)]
mod sample_tests {
    use super::*;

    #[test]
    fn an_answer_to_the_sample_is_ignored_and_nothing_is_learned() {
        // Even if something were pending under the sample id, its answer is
        // dropped before it reaches the waiting dictation (which is what
        // pastes and learns).
        let (tx, mut rx) = oneshot::channel();
        lock(&PENDING)
            .get_or_insert_with(HashMap::new)
            .insert(SAMPLE_ID, Pending { tx, clip: None });
        answer_unsure(
            SAMPLE_ID,
            UnsureAnswer::Typed {
                text: "Friday".into(),
            },
        );
        assert!(matches!(
            rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        lock(&PENDING).as_mut().map(|m| m.remove(&SAMPLE_ID));
    }

    #[test]
    fn real_question_ids_never_reach_the_sample_id() {
        assert!(NEXT_ID.load(Ordering::Relaxed) < SAMPLE_ID);
    }
}
