//! Long-form chunking: long audio is decoded in chunks cut at pauses, because
//! most models' accuracy degrades past 30-40 s of audio in one run.
//!
//! Cuts come from per-frame voice activity probabilities. Every duration here
//! is in samples of 16 kHz audio, never in frames, so any detector's frame size
//! works with the same rules. The thresholds are Silero's.
//!
//! Ported from pi-voice's `chunking.ts`. The cut plan is the same; the Rust
//! version returns chunks for the caller to decode rather than decoding them.

use std::ops::Range;

use anyhow::Result;
use log::{debug, warn};
use once_cell::sync::Lazy;
use regex::Regex;
use transcribe_cpp::Transcript;

use super::constants;
use super::text::build_match_key;
use super::vad::SpeechScorer;

const RATE: usize = constants::WHISPER_SAMPLE_RATE as usize;

const TARGET_SECONDS: f64 = 30.0;
/// Audio up to this many samples is decoded in one piece; longer audio is cut.
const MAX_CHUNK_SAMPLES: usize = 40 * RATE;
const MIN_CHUNK_SAMPLES: usize = 5 * RATE;
/// Live, a cut is only final once this much audio past its window is scored:
/// then no cut it allows can leave a short rest, so live cuts match the plan
/// for the whole clip.
const LOOKAHEAD_SAMPLES: usize = MIN_CHUNK_SAMPLES;

/// The cut rule of a live recording. Batch audio is cut by the plan above, with
/// lookahead, because it has all its audio. A recording is cut at the first
/// confirmed pause once `min_chunk` of audio is waiting, so most of a 20 to
/// 40 s dictation is decoded by the time the key is released. A cut sits at
/// least `pause / 2` inside the silence on both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveCuts {
    /// Audio that must be waiting before a cut is allowed, in samples.
    pub min_chunk: usize,
    /// Silence that confirms a pause, in samples.
    pub pause: usize,
}

impl LiveCuts {
    pub const DEFAULT: LiveCuts = LiveCuts {
        min_chunk: LIVE_MIN_CHUNK_SAMPLES,
        pause: LIVE_PAUSE_SAMPLES,
    };
}

const LIVE_MIN_CHUNK_SAMPLES: usize = 8 * RATE;
/// Chosen on 20 LibriSpeech clips of 20 to 60 s with whisper-small: 8 s and
/// 700 ms cost no WER against decoding the whole clip, where 500 ms cut
/// inside breaths and cost 1.3 points.
const LIVE_PAUSE_SAMPLES: usize = 700 * RATE / 1000;

// Silero's `get_speech_timestamps` defaults, as `VadSession::run` applies them.
const THRESHOLD: f32 = 0.5;
const NEG_THRESHOLD: f32 = THRESHOLD - 0.15;
const MIN_SPEECH_SAMPLES: usize = 250 * RATE / 1000;
const MIN_SILENCE_SAMPLES: usize = 100 * RATE / 1000;
const SPEECH_PAD_SAMPLES: usize = 30 * RATE / 1000;

/// Speech segments, in samples, from per-frame speech probabilities: Silero's
/// `get_speech_timestamps` without a maximum speech length. `samples` is the
/// length of the audio the probabilities score.
fn speech_segments(probs: &[f32], frame_samples: usize, samples: usize) -> Vec<Range<usize>> {
    let mut segments: Vec<Range<usize>> = Vec::new();
    let mut triggered = false;
    let mut start = 0;
    let mut temp_end: Option<usize> = None;
    for (i, &prob) in probs.iter().enumerate() {
        let at = i * frame_samples;
        if prob >= THRESHOLD {
            temp_end = None;
            if !triggered {
                triggered = true;
                start = at;
            }
            continue;
        }
        if prob < NEG_THRESHOLD && triggered {
            let end = *temp_end.get_or_insert(at);
            if at - end < MIN_SILENCE_SAMPLES {
                continue;
            }
            if end - start > MIN_SPEECH_SAMPLES {
                segments.push(start..end);
            }
            triggered = false;
            temp_end = None;
        }
    }
    if triggered && samples.saturating_sub(start) > MIN_SPEECH_SAMPLES {
        segments.push(start..samples);
    }

    for i in 0..segments.len() {
        if i == 0 {
            segments[0].start = segments[0].start.saturating_sub(SPEECH_PAD_SAMPLES);
        }
        if i + 1 == segments.len() {
            segments[i].end = (segments[i].end + SPEECH_PAD_SAMPLES).min(samples);
            continue;
        }
        let silence = segments[i + 1].start - segments[i].end;
        let pad = if silence < 2 * SPEECH_PAD_SAMPLES {
            silence / 2
        } else {
            SPEECH_PAD_SAMPLES
        };
        segments[i].end = (segments[i].end + pad).min(samples);
        segments[i + 1].start = segments[i + 1].start.saturating_sub(pad);
    }
    segments
}

/// A place a chunk may end: the middle of a pause.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CutCandidate {
    cut: usize,
    gap_seconds: f64,
}

/// One candidate in the middle of each pause, lead-in and tail included.
fn cut_candidates(segments: &[Range<usize>], samples: usize) -> Vec<CutCandidate> {
    let mut candidates = Vec::new();
    let mut silence_start = 0;
    for segment in segments
        .iter()
        .cloned()
        .chain(std::iter::once(samples..samples))
    {
        if segment.start > silence_start {
            candidates.push(CutCandidate {
                cut: (silence_start + segment.start) / 2,
                gap_seconds: (segment.start - silence_start) as f64 / RATE as f64,
            });
        }
        silence_start = silence_start.max(segment.end);
    }
    candidates
}

/// Greedy, left to right from `from`: each cut is the best-scoring pause
/// 5-40 s after the previous one, preferring long pauses near 30 s and ones
/// that leave at least 5 s after them. With no pause, it is a hard cut at 40 s,
/// or halfway when that would leave under 5 s. Audio of 40 s or less is never
/// cut. `candidates` must be in order.
fn plan_cuts(candidates: &[CutCandidate], samples: usize, from: usize) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut start = from;
    // Each window starts after the last, so earlier candidates never return.
    let mut first = 0;
    while samples - start > MAX_CHUNK_SAMPLES {
        while first < candidates.len() && candidates[first].cut < start + MIN_CHUNK_SAMPLES {
            first += 1;
        }
        // A pause that leaves under 5 s is only used when no other pause will do.
        let mut best: Option<(usize, f64)> = None;
        let mut fallback: Option<(usize, f64)> = None;
        for candidate in candidates[first..]
            .iter()
            .take_while(|candidate| candidate.cut <= start + MAX_CHUNK_SAMPLES)
        {
            let position = (candidate.cut - start) as f64 / RATE as f64;
            let off_target = if position > TARGET_SECONDS {
                0.1 * (position - TARGET_SECONDS)
            } else {
                0.05 * (TARGET_SECONDS - position)
            };
            let score = candidate.gap_seconds.min(1.0) - off_target;
            if samples - candidate.cut >= MIN_CHUNK_SAMPLES
                && best.is_none_or(|(_, best)| score > best)
            {
                best = Some((candidate.cut, score));
            }
            if fallback.is_none_or(|(_, fallback)| score > fallback) {
                fallback = Some((candidate.cut, score));
            }
        }
        let hard_cut = if samples - start < MAX_CHUNK_SAMPLES + MIN_CHUNK_SAMPLES {
            start + (samples - start) / 2
        } else {
            start + MAX_CHUNK_SAMPLES
        };
        start = best.or(fallback).map_or(hard_cut, |(cut, _)| cut);
        cuts.push(start);
    }
    cuts
}

/// The first confirmed pause a live recording may be cut at: after `start`
/// plus `min_chunk`, with `pause / 2` of silence on each side of the cut, all
/// of it scored. The cut does not depend on how much audio is scored beyond
/// that, so audio fed in pieces is cut where the whole clip would be.
fn live_cut(
    segments: &[Range<usize>],
    probs: &[f32],
    frame_samples: usize,
    scored: usize,
    start: usize,
    rule: LiveCuts,
) -> Option<usize> {
    let half = rule.pause / 2;
    let mut silence_start = start;
    // Speech that began after the last segment ended but is too short to be a
    // segment yet still ends the silence: without this a pause would be
    // confirmed here that the whole clip, scored in one go, would not have.
    let last_end = segments.last().map_or(0, |segment| segment.end).max(start);
    let onset = probs
        .iter()
        .enumerate()
        .skip(last_end.div_ceil(frame_samples))
        .find(|(_, &prob)| prob >= THRESHOLD)
        .map(|(i, _)| {
            (i * frame_samples)
                .saturating_sub(SPEECH_PAD_SAMPLES)
                .max(last_end)
        });
    let scored = onset.unwrap_or(scored);
    for segment in segments
        .iter()
        .cloned()
        .chain(std::iter::once(scored..scored))
    {
        if segment.end <= start && segment.start < scored {
            continue;
        }
        if segment.start > silence_start {
            let cut = (silence_start + half).max(start + rule.min_chunk);
            if cut + half <= segment.start {
                return Some(cut);
            }
        }
        silence_start = silence_start.max(segment.end);
    }
    None
}

/// Makes a fresh scorer for one clip.
pub type MakeScorer = Box<dyn Fn() -> Result<Box<dyn SpeechScorer>> + Send>;

/// Cuts audio into chunks at pauses as it arrives, and hands each back once
/// its cut is certain, so it can be decoded while the user is still
/// speaking. Pushed all at once, a clip is cut exactly as it is live: the
/// same scores and the same plan.
///
/// If the audio can't be scored (the VAD fails to load or to run), nothing
/// more is cut and the rest is one chunk: chunking only places cuts, so the
/// audio is still decoded, as it would be without chunking.
pub struct Chunker {
    make_scorer: MakeScorer,
    /// Made the first time audio has to be scored, so a clip short enough to
    /// be one chunk never loads a VAD.
    scorer: Option<Box<dyn SpeechScorer>>,
    /// The scorer's frame size, once it is made.
    frame_samples: usize,
    /// Set when scoring fails: no more cuts.
    uncut: bool,
    /// Audio from `start` on; everything before it is already in a chunk.
    pending: Vec<f32>,
    /// One speech probability per whole frame from the beginning. Audio is
    /// only scored once a cut has to be planned, so a clip short enough to
    /// be one chunk is never scored.
    probs: Vec<f32>,
    start: usize,
    len: usize,
    /// The cut rule of a live recording; `None` plans cuts as a batch clip.
    live: Option<LiveCuts>,
}

impl Chunker {
    /// `make_scorer` must make a fresh scorer: scores carry on from what it
    /// saw before.
    pub fn new(make_scorer: MakeScorer) -> Self {
        Self {
            make_scorer,
            scorer: None,
            frame_samples: 0,
            uncut: false,
            pending: Vec::new(),
            probs: Vec::new(),
            start: 0,
            len: 0,
            live: None,
        }
    }

    /// A chunker for a live recording: cut by `rule`, and by the batch plan
    /// where no pause comes.
    pub fn live(make_scorer: MakeScorer, rule: LiveCuts) -> Self {
        Self {
            live: Some(rule),
            ..Self::new(make_scorer)
        }
    }

    /// Samples pushed so far, chunked or not. A caller checks this against
    /// the whole recording before trusting the chunks.
    pub fn samples(&self) -> usize {
        self.len
    }

    /// Audio since the last cut: the chunk still open, not yet decoded.
    pub fn open_audio(&self) -> &[f32] {
        &self.pending
    }

    /// Adds audio. Returns the chunks whose cuts this made certain, in order.
    /// A whole clip pushed at once is moved in, not copied.
    pub fn push(&mut self, pcm: impl Into<Vec<f32>>) -> Vec<Vec<f32>> {
        let pcm = pcm.into();
        self.len += pcm.len();
        if self.pending.is_empty() {
            self.pending = pcm;
        } else {
            self.pending.extend_from_slice(&pcm);
        }
        let waiting = self.len - self.start;
        let live_ready = self
            .live
            .is_some_and(|rule| waiting >= rule.min_chunk + rule.pause);
        if self.uncut || !(live_ready || waiting > MAX_CHUNK_SAMPLES + LOOKAHEAD_SAMPLES) {
            return Vec::new();
        }
        // Plan over whole frames only; a partial one waits for the rest.
        let scored = match self.score(false) {
            Ok(scored) => scored,
            Err(e) => {
                self.stop_cutting(e);
                return Vec::new();
            }
        };
        let mut chunks = Vec::new();
        if let Some(rule) = self.live {
            // Each cut moves the start, so the next may follow at once.
            loop {
                let segments = speech_segments(&self.probs, self.frame_samples, scored);
                let Some(cut) = live_cut(
                    &segments,
                    &self.probs,
                    self.frame_samples,
                    scored,
                    self.start,
                    rule,
                ) else {
                    break;
                };
                chunks.push(self.take_until(cut));
            }
        }
        if scored - self.start <= MAX_CHUNK_SAMPLES + LOOKAHEAD_SAMPLES {
            return chunks;
        }
        let segments = speech_segments(&self.probs, self.frame_samples, scored);
        // A pause still open at the end moves its midpoint as it grows: wait
        // for speech.
        if segments.last().map(|segment| segment.end) != Some(scored) {
            return chunks;
        }
        // One plan, committed while each cut's whole window plus the lookahead
        // is scored.
        let cuts = plan_cuts(&cut_candidates(&segments, scored), scored, self.start);
        for cut in cuts {
            if scored - self.start <= MAX_CHUNK_SAMPLES + LOOKAHEAD_SAMPLES {
                break;
            }
            chunks.push(self.take_until(cut));
        }
        chunks
    }

    /// Cuts what is left and returns the remaining chunks, in order. Nothing
    /// more is pushed after.
    pub fn finish(&mut self) -> Vec<Vec<f32>> {
        let mut chunks = Vec::new();
        if !self.uncut && self.len - self.start > MAX_CHUNK_SAMPLES {
            match self.score(true) {
                Ok(_) => {
                    let segments = speech_segments(&self.probs, self.frame_samples, self.len);
                    let cuts =
                        plan_cuts(&cut_candidates(&segments, self.len), self.len, self.start);
                    for cut in cuts {
                        chunks.push(self.take_until(cut));
                    }
                }
                Err(e) => self.stop_cutting(e),
            }
        }
        if self.len > self.start {
            chunks.push(self.take_until(self.len));
        }
        chunks
    }

    /// Scores every frame not yet scored, making the scorer first if this is
    /// the first time: whole frames only, or with `pad_last` the partial last
    /// frame too, zero padded. Returns how many samples are scored.
    fn score(&mut self, pad_last: bool) -> Result<usize> {
        if self.scorer.is_none() {
            // Nothing is cut before the first score, so a fresh scorer starts
            // at the first sample, as it must.
            debug_assert!(self.start == 0 && self.probs.is_empty());
            let scorer = (self.make_scorer)()?;
            self.frame_samples = scorer.frame_samples();
            assert!(self.frame_samples > 0, "VAD frame size must be non-zero");
            self.scorer = Some(scorer);
        }
        let scorer = self.scorer.as_mut().expect("the scorer was made above");
        let frame = self.frame_samples;
        let scored = self.probs.len() * frame;
        // Cuts only fall in scored audio, so its unscored rest is pending.
        let from = scored - self.start;
        let whole = (self.len - scored) / frame * frame;
        if whole > 0 {
            self.probs
                .extend(scorer.score(&self.pending[from..from + whole])?);
        }
        if pad_last && self.len > scored + whole {
            let mut tail = self.pending[from + whole..].to_vec();
            tail.resize(frame, 0.0);
            self.probs.extend(scorer.score(&tail)?);
            return Ok(self.len);
        }
        Ok(scored + whole)
    }

    /// Scoring failed: nothing more is cut, so the rest is one chunk.
    fn stop_cutting(&mut self, e: anyhow::Error) {
        warn!(
            "Voice activity detection failed at {:.1}s; decoding the rest in one piece: {:#}",
            seconds(self.len),
            e
        );
        self.uncut = true;
    }

    fn take_until(&mut self, cut: usize) -> Vec<f32> {
        debug!(
            "Long-form chunk: {:.1}-{:.1}s",
            seconds(self.start),
            seconds(cut)
        );
        let chunk = self.pending.drain(..cut - self.start).collect();
        self.start = cut;
        chunk
    }
}

/// Scripts written without spaces between words, and CJK punctuation. The
/// katakana length mark and middle dot belong to no one script.
static UNSPACED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Bopomofo}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}\x{30fb}\x{30fc}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]",
    )
    .unwrap()
});

pub(crate) fn is_unspaced(c: char) -> bool {
    UNSPACED.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Chunk texts in order: a space between two chunks unless either side is
/// unspaced script.
pub fn join_transcripts<S: AsRef<str>>(texts: &[S]) -> String {
    let mut joined = String::new();
    let mut last: Option<char> = None;
    for text in texts {
        let text = text.as_ref().trim();
        let Some(first) = text.chars().next() else {
            continue;
        };
        if last.is_some_and(|last| !is_unspaced(last) && !is_unspaced(first)) {
            joined.push(' ');
        }
        joined.push_str(text);
        last = text.chars().last();
    }
    joined
}

/// Seconds of the previous chunk's audio decoded ahead of each next chunk, so
/// the model sees both sides of a cut. Tuned on the transform eval corpus.
pub const CONTEXT_S: f64 = 4.0;
const CONTEXT_SAMPLES: usize = (CONTEXT_S * RATE as f64) as usize;

/// The audio decoded ahead of the chunk that follows `prev`: its last
/// `CONTEXT_S`, or all of it when it is shorter.
pub fn context_tail(prev: &[f32]) -> &[f32] {
    tail_of(prev, CONTEXT_SAMPLES)
}

fn tail_of(prev: &[f32], samples: usize) -> &[f32] {
    &prev[prev.len().saturating_sub(samples)..]
}

/// Whether a word closes a sentence (trailing quotes and brackets ignored).
pub(crate) fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', '\u{201D}', '\u{2019}', ')', ']'])
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '\u{2026}'))
}

/// Shifts a transcript's word and token times by `offset_ms`.
fn shift_times(transcript: &mut Transcript, offset_ms: i64) {
    for word in &mut transcript.words {
        word.t0_ms += offset_ms;
        word.t1_ms += offset_ms;
    }
    for token in &mut transcript.tokens {
        token.t0_ms += offset_ms;
        token.t1_ms += offset_ms;
    }
}

/// Splits a decode of `context + chunk` at the end of the context and joins
/// the result to `prev`, the transcript of the chunk before.
///
/// The words whose midpoint falls inside the first `ctx_ms` are the context's
/// and are dropped; the rest are the chunk's own, with times moved by
/// `offset_ms` (the chunk's start minus `ctx_ms`). Only the junction is taken
/// from the context's words: when the model, seeing both sides, ends no
/// sentence after the last context word, `prev` loses its closing `.`, `?` or
/// `!` (a comma or similar the model wrote there takes its place), and the
/// chunk's own first word keeps the casing the joint decode gave it. `prev`'s
/// words are never replaced.
///
/// `None` when the joint decode can't be used (no word times, no own words,
/// unspaced script): the caller decodes the chunk alone.
pub fn stitch_context(
    prev: &mut Transcript,
    joint: Transcript,
    ctx_ms: i64,
    offset_ms: i64,
) -> Option<Transcript> {
    let own_from = joint
        .words
        .partition_point(|w| (w.t0_ms + w.t1_ms) / 2 < ctx_ms);
    if own_from >= joint.words.len() {
        return None;
    }
    let own_words = &joint.words[own_from..];
    let text = own_words
        .iter()
        .map(|w| w.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() || text.chars().any(is_unspaced) {
        return None;
    }
    if let Some(last) = joint.words[..own_from].last() {
        let prev_text = prev.text.trim_end();
        if !ends_sentence(&last.text) && prev_text.ends_with(['.', '?', '!']) {
            let stripped = prev_text.trim_end_matches(['.', '?', '!']);
            // "..." is a trailing-off, not a sentence end: leave it.
            if prev_text.len() - stripped.len() == 1 {
                let mut joined = stripped.to_string();
                if let Some(mark) = last
                    .text
                    .trim()
                    .chars()
                    .last()
                    .filter(|c| ",;:".contains(*c))
                {
                    joined.push(mark);
                }
                prev.text = joined;
            }
        }
    }
    let mut words = joint.words[own_from..].to_vec();
    let first_token = words
        .iter()
        .find_map(|w| usize::try_from(w.first_token).ok())
        .filter(|&f| f <= joint.tokens.len());
    let mut tokens = Vec::new();
    if let Some(first_token) = first_token {
        tokens = joint.tokens[first_token..].to_vec();
        for word in &mut words {
            if word.first_token >= 0 {
                word.first_token -= first_token as i32;
            }
        }
        for token in &mut tokens {
            if token.word_index >= 0 {
                token.word_index -= own_from as i32;
            }
        }
    }
    let mut own = Transcript {
        raw_text: text.clone(),
        text,
        language: joint.language,
        timestamp_kind: joint.timestamp_kind,
        words,
        tokens,
        timings: joint.timings,
        ..Transcript::default()
    };
    shift_times(&mut own, offset_ms);
    Some(own)
}

/// Decodes chunks in order with the end of the chunk before as left context,
/// so a cut that falls inside a sentence doesn't read as a sentence break.
/// Holds what carries from one chunk to the next; the decoding itself is the
/// caller's closure, so the app and the eval share one implementation.
pub struct ContextDecoder {
    enabled: bool,
    context_samples: usize,
    tail: Vec<f32>,
    elapsed: usize,
}

impl ContextDecoder {
    /// `enabled: false` decodes every chunk alone (times are still absolute).
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            context_samples: CONTEXT_SAMPLES,
            tail: Vec::new(),
            elapsed: 0,
        }
    }

    /// A context of `seconds` instead of [`CONTEXT_S`], for tuning.
    pub fn with_context_secs(mut self, seconds: f64) -> Self {
        self.context_samples = (seconds * RATE as f64) as usize;
        self
    }

    /// Decodes `chunk` and appends its transcript to `done`. `decode` gets the
    /// left context (empty for a plain decode) and the chunk, and returns the
    /// transcript with how many milliseconds of the audio it decoded came
    /// before the chunk. Word and token times in `done` are milliseconds from
    /// the start of the first chunk.
    pub fn push<E>(
        &mut self,
        done: &mut Vec<Transcript>,
        chunk: Vec<f32>,
        mut decode: impl FnMut(&[f32], Vec<f32>) -> Result<(Transcript, i64), E>,
    ) -> Result<(), E> {
        let start_ms = (self.elapsed * 1000 / RATE) as i64;
        let mut stitched = None;
        if self.usable(done) {
            let tail = std::mem::take(&mut self.tail);
            let (joint, ctx_ms) = decode(&tail, chunk.clone())?;
            if joint.words.is_empty() && !joint.text.trim().is_empty() {
                // No word times from this model: context can't be used.
                debug!("Long-form context off: the model returns no word times");
                self.enabled = false;
            }
            if let Some(prev) = done.last_mut() {
                stitched = stitch_context(prev, joint, ctx_ms, start_ms - ctx_ms);
            }
        }
        let transcript = match stitched {
            Some(own) => own,
            None => {
                let (mut alone, _) = decode(&[], chunk.clone())?;
                shift_times(&mut alone, start_ms);
                alone
            }
        };
        done.push(transcript);
        self.tail = tail_of(&chunk, self.context_samples).to_vec();
        self.elapsed += chunk.len();
        Ok(())
    }

    /// Decodes `chunk` as [`push`](Self::push) would if it were the next
    /// chunk, keeping nothing, so a live preview reads what the final decode
    /// will. Returns the chunk's transcript (times from the chunk's start)
    /// and, when the context changed how the chunk before ends, that chunk's
    /// new text.
    pub fn peek<E>(
        &self,
        done: &[Transcript],
        chunk: Vec<f32>,
        mut decode: impl FnMut(&[f32], Vec<f32>) -> Result<(Transcript, i64), E>,
    ) -> Result<(Transcript, Option<String>), E> {
        if self.usable(done) {
            let (joint, ctx_ms) = decode(&self.tail, chunk.clone())?;
            if let Some(mut prev) = done.last().cloned() {
                if let Some(own) = stitch_context(&mut prev, joint, ctx_ms, -ctx_ms) {
                    let before = done.last().map(|t| t.text.as_str());
                    let changed = (before != Some(prev.text.as_str())).then_some(prev.text);
                    return Ok((own, changed));
                }
            }
        }
        let (alone, _) = decode(&[], chunk)?;
        Ok((alone, None))
    }

    /// Whether the next chunk is decoded with the end of the one before.
    fn usable(&self, done: &[Transcript]) -> bool {
        self.enabled
            && !self.tail.is_empty()
            && done.last().is_some_and(|prev| {
                let text = prev.text.trim();
                !text.is_empty() && !text.chars().last().is_some_and(is_unspaced)
            })
    }
}

/// Every word's (start, end) in milliseconds from the start of the audio, one
/// per row of [`super::word_confidences`], for chunks decoded by
/// [`ContextDecoder`]. `None` when a chunk with text has no word times.
pub fn chunk_timings(transcripts: &[Transcript]) -> Option<Vec<(i64, i64)>> {
    let mut timings = Vec::new();
    for transcript in transcripts {
        if transcript.words.is_empty() {
            if transcript.text.trim().is_empty() {
                continue;
            }
            return None;
        }
        timings.extend(
            transcript
                .words
                .iter()
                .filter(|w| !build_match_key(&w.text).is_empty())
                .map(|w| (w.t0_ms, w.t1_ms)),
        );
    }
    Some(timings)
}

fn seconds(samples: usize) -> f64 {
    samples as f64 / RATE as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_toolkit::vad::{VadFrame, VoiceActivityDetector};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const FRAME: usize = 512;

    fn s(seconds: f64) -> usize {
        (seconds * RATE as f64).round() as usize
    }

    /// Frame probabilities: speech everywhere except the given pauses, in seconds.
    fn probs_with_pauses(seconds: f64, pauses: &[(f64, f64)]) -> Vec<f32> {
        (0..s(seconds) / FRAME)
            .map(|i| {
                let at = (i * FRAME) as f64 / RATE as f64;
                if pauses.iter().any(|&(start, end)| at >= start && at < end) {
                    0.0
                } else {
                    1.0
                }
            })
            .collect()
    }

    /// Cut positions, in tenths of a second.
    fn plan(seconds: f64, pauses: &[(f64, f64)]) -> Vec<f64> {
        let samples = s(seconds);
        let segments = speech_segments(&probs_with_pauses(seconds, pauses), FRAME, samples);
        plan_cuts(&cut_candidates(&segments, samples), samples, 0)
            .into_iter()
            .map(|cut| (cut as f64 / RATE as f64 * 10.0).round() / 10.0)
            .collect()
    }

    fn lengths(chunks: &[Vec<f32>]) -> Vec<usize> {
        chunks.iter().map(Vec::len).collect()
    }

    /// Where chunks end, except the last, in tenths of a second.
    fn cuts(chunks: &[Vec<f32>]) -> Vec<f64> {
        let mut end = 0;
        chunks[..chunks.len().saturating_sub(1)]
            .iter()
            .map(|chunk| {
                end += chunk.len();
                (end as f64 / RATE as f64 * 10.0).round() / 10.0
            })
            .collect()
    }

    #[test]
    fn cuts_prefer_long_pauses_near_30s() {
        assert!(
            plan(40.0, &[(20.0, 21.0)]).is_empty(),
            "40 s or less is never cut"
        );
        // A 1 s pause at 28-29 s beats a short one right at 30 s; 41.5 s
        // remain, so cut again.
        assert_eq!(
            plan(70.0, &[(28.0, 29.0), (30.0, 30.2), (55.0, 56.0)]),
            vec![28.5, 55.5]
        );
        // Without any pause, cuts are hard 40 s ones.
        assert_eq!(plan(100.0, &[]), vec![40.0, 80.0]);
        // A pause under 5 s in is never used.
        assert_eq!(plan(60.0, &[(2.0, 3.0)]), vec![40.0]);
    }

    #[test]
    fn cuts_avoid_leaving_a_short_last_chunk() {
        // The pause at 38 s would leave 4 s, so the weaker one at 10 s wins.
        assert_eq!(plan(42.0, &[(9.8, 10.2), (37.5, 38.5)]), vec![10.0]);
        // Without a pause, a short rest is split evenly instead of cut at 40 s.
        assert_eq!(plan(84.0, &[]), vec![40.0, 62.0]);
        // A pause that leaves a short rest still beats cutting mid-speech.
        assert_eq!(plan(40.5, &[(38.8, 39.2)]), vec![39.0]);
    }

    #[test]
    fn joins_put_spaces_only_between_spaced_scripts() {
        assert_eq!(
            join_transcripts(&[" Hello there. ", "", "General Kenobi."]),
            "Hello there. General Kenobi."
        );
        assert_eq!(
            join_transcripts(&["今天天气很好。", "我们去公园吧。"]),
            "今天天气很好。我们去公园吧。"
        );
        assert_eq!(join_transcripts(&["I said", "你好"]), "I said你好");
        assert_eq!(
            join_transcripts(&["안녕하세요.", "반갑습니다."]),
            "안녕하세요. 반갑습니다."
        );
        // CJK Extension B, outside the Basic Multilingual Plane.
        assert_eq!(join_transcripts(&["你好𠀀", "我们"]), "你好𠀀我们");
    }

    /// Scores each frame with its first sample, so a test clip carries its
    /// own probabilities. Counts the frames it scores, and fails on the
    /// `fail_on`th call (from 0).
    struct ScriptedScorer {
        scored: Arc<AtomicUsize>,
        calls: usize,
        fail_on: Option<usize>,
    }

    impl VoiceActivityDetector for ScriptedScorer {
        fn push_frame<'a>(&'a mut self, _frame: &'a [f32]) -> Result<VadFrame<'a>> {
            unreachable!("chunking only scores")
        }

        fn frame_samples(&self) -> usize {
            FRAME
        }
    }

    impl SpeechScorer for ScriptedScorer {
        fn score(&mut self, frames: &[f32]) -> Result<Vec<f32>> {
            assert!(frames.len().is_multiple_of(FRAME), "whole frames only");
            self.calls += 1;
            if self.fail_on == Some(self.calls - 1) {
                anyhow::bail!("scripted VAD failure");
            }
            self.scored
                .fetch_add(frames.len() / FRAME, Ordering::Relaxed);
            Ok(frames.chunks(FRAME).map(|frame| frame[0]).collect())
        }
    }

    /// How many scorers a chunker made, and how many frames they scored.
    #[derive(Clone, Default)]
    struct Counts {
        made: Arc<AtomicUsize>,
        scored: Arc<AtomicUsize>,
    }

    fn scripted(fail_on: Option<usize>) -> (Chunker, Counts) {
        let counts = Counts::default();
        let make = {
            let counts = counts.clone();
            move || {
                counts.made.fetch_add(1, Ordering::Relaxed);
                let scorer = ScriptedScorer {
                    scored: Arc::clone(&counts.scored),
                    calls: 0,
                    fail_on,
                };
                Ok(Box::new(scorer) as Box<dyn SpeechScorer>)
            }
        };
        (Chunker::new(Box::new(make)), counts)
    }

    fn chunker() -> (Chunker, Counts) {
        scripted(None)
    }

    /// Audio whose every frame holds its own probability.
    fn clip(probs: &[f32]) -> Vec<f32> {
        probs.iter().flat_map(|&p| [p; FRAME]).collect()
    }

    /// 100 s of audio, with pauses at 29-30 s and 58-59 s.
    fn long_clip() -> Vec<f32> {
        clip(&probs_with_pauses(100.0, &[(29.0, 30.0), (58.0, 59.0)]))
    }

    #[test]
    fn live_chunks_arrive_before_the_end_at_the_same_cuts() {
        // A partial last frame, scored padded.
        let mut pcm = long_clip();
        pcm.extend([1.0; 100]);
        let (mut once, _) = chunker();
        let mut offline = once.push(&pcm[..]);
        offline.extend(once.finish());
        // The pauses' midpoints, then the 41.5 s left split evenly.
        assert_eq!(cuts(&offline), vec![29.5, 58.5, 79.3]);

        // Pieces that split frames, as the recorder's do.
        let (mut chunker, counts) = chunker();
        let mut live = Vec::new();
        for piece in pcm.chunks(FRAME * 3 + 7) {
            live.extend(chunker.push(piece));
        }
        // A cut is made whenever more than 45 s is waiting: 2 of the 4 chunks
        // before the end.
        assert_eq!(live.len(), 2, "chunks are ready while audio still arrives");
        live.extend(chunker.finish());
        assert_eq!(lengths(&live), lengths(&offline));
        assert_eq!(live.concat(), pcm, "every sample once, in order");

        // One stateful scorer for the clip, scoring each frame once.
        assert_eq!(counts.made.load(Ordering::Relaxed), 1);
        assert_eq!(
            counts.scored.load(Ordering::Relaxed),
            pcm.len().div_ceil(FRAME)
        );
    }

    #[test]
    fn live_cuts_wait_for_a_pause_to_end() {
        // At 45 s the pause so far is 34-45 s, a cut at 39.5 s; the whole
        // pause's midpoint, 42 s, is out of reach, so the plan cuts at 40 s.
        let pcm = clip(&probs_with_pauses(90.0, &[(34.0, 50.0)]));
        let planned = vec![s(40.0), s(40.0), pcm.len() - s(80.0)];

        let (mut chunker, _) = chunker();
        let mut live = Vec::new();
        for piece in pcm.chunks(16 * FRAME) {
            live.extend(chunker.push(piece));
        }
        live.extend(chunker.finish());
        assert_eq!(lengths(&live), planned);
    }

    #[test]
    fn audio_that_is_one_chunk_never_loads_a_vad() {
        let probs = probs_with_pauses(40.0, &[(20.0, 21.0)]);
        let pcm = clip(&probs);
        let (mut chunker, counts) = chunker();
        for frame in pcm.chunks(FRAME) {
            assert!(chunker.push(frame).is_empty());
        }
        assert_eq!(lengths(&chunker.finish()), vec![pcm.len()]);
        assert_eq!(counts.made.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_vad_failure_leaves_the_rest_in_one_piece() {
        // The VAD fails on its second score, after the first chunk is out.
        let pcm = long_clip();
        let (mut chunker, _) = scripted(Some(1));
        let mut chunks = Vec::new();
        for frame in pcm.chunks(FRAME) {
            chunks.extend(chunker.push(frame));
        }
        assert_eq!(chunks.len(), 1);
        chunks.extend(chunker.finish());
        assert_eq!(cuts(&chunks), vec![29.5]);
        assert_eq!(chunks.concat(), pcm, "no audio lost");
    }

    /// Stands in for the engine: text that depends on a chunk's audio alone.
    fn fake_decode(chunk: &[f32]) -> String {
        format!("chunk of {} samples.", chunk.len())
    }

    #[test]
    fn audio_fed_in_pieces_joins_to_the_text_of_the_all_at_once_decode() {
        let mut pcm = long_clip();
        pcm.extend([1.0; 100]);

        let (mut once, _) = chunker();
        let mut all_at_once = once.push(&pcm[..]);
        all_at_once.extend(once.finish());

        // Each chunk is decoded the moment it is handed back, as it is live,
        // so none is decoded twice and the rest is left for the end.
        let (mut live, _) = chunker();
        let mut chunks = Vec::new();
        let mut decoded = Vec::new();
        for piece in pcm.chunks(FRAME * 5 + 3) {
            for chunk in live.push(piece) {
                decoded.push(fake_decode(&chunk));
                chunks.push(chunk);
            }
        }
        let decoded_while_recording = decoded.len();
        for chunk in live.finish() {
            decoded.push(fake_decode(&chunk));
            chunks.push(chunk);
        }

        assert!(decoded_while_recording > 0, "chunks decode before the end");
        assert!(decoded_while_recording < decoded.len(), "the last is left");
        assert_eq!(cuts(&chunks), cuts(&all_at_once));
        assert_eq!(
            join_transcripts(&decoded),
            join_transcripts(
                &all_at_once
                    .iter()
                    .map(|c| fake_decode(c))
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(chunks.len(), decoded.len(), "one decode per chunk");
    }

    fn live_chunker(rule: LiveCuts) -> Chunker {
        let counts = Counts::default();
        let make = move || {
            Ok(Box::new(ScriptedScorer {
                scored: Arc::clone(&counts.scored),
                calls: 0,
                fail_on: None,
            }) as Box<dyn SpeechScorer>)
        };
        Chunker::live(Box::new(make), rule)
    }

    /// Where live chunks end, except the last, in tenths of a second.
    fn live_cuts_of(pcm: &[f32], piece: usize, rule: LiveCuts) -> Vec<f64> {
        let mut chunker = live_chunker(rule);
        let mut chunks = Vec::new();
        for part in pcm.chunks(piece) {
            chunks.extend(chunker.push(part));
        }
        chunks.extend(chunker.finish());
        assert_eq!(chunks.concat(), pcm, "every sample once, in order");
        cuts(&chunks)
    }

    #[test]
    fn live_cut_waits_for_the_minimum_then_takes_the_first_confirmed_pause() {
        // Pauses at 3-4 s (too early), 9-10 s and 17-18 s.
        let pcm = clip(&probs_with_pauses(
            25.0,
            &[(3.0, 4.0), (9.0, 10.0), (17.0, 18.0)],
        ));
        let planned = live_cuts_of(&pcm, pcm.len(), LiveCuts::DEFAULT);
        // The 9-10 s pause is the first after 8 s, cut 0.35 s into it (past
        // the 30 ms speech pad); the next minimum is 17.4 s, inside the
        // 17-18 s pause.
        assert_eq!(planned, vec![9.4, 17.4]);
    }

    #[test]
    fn live_cuts_do_not_depend_on_how_audio_is_fed() {
        let pcm = clip(&probs_with_pauses(
            40.0,
            &[(9.0, 10.0), (19.0, 19.7), (30.0, 31.0)],
        ));
        let once = live_cuts_of(&pcm, pcm.len(), LiveCuts::DEFAULT);
        assert!(!once.is_empty());
        for piece in [FRAME, FRAME * 3 + 7, 16 * FRAME, 4000] {
            assert_eq!(live_cuts_of(&pcm, piece, LiveCuts::DEFAULT), once);
        }
    }

    #[test]
    fn live_chunks_arrive_while_audio_is_still_coming() {
        let pcm = clip(&probs_with_pauses(30.0, &[(9.0, 10.0), (20.0, 21.0)]));
        let mut chunker = live_chunker(LiveCuts::DEFAULT);
        let mut ready = 0;
        for part in pcm.chunks(FRAME * 3 + 7) {
            ready += chunker.push(part).len();
        }
        assert_eq!(ready, 2, "both pauses are cut before the recording ends");
    }

    #[test]
    fn live_cut_ignores_a_pause_shorter_than_the_rule() {
        // A 0.6 s gap is no pause; 0.8 s is.
        let short = clip(&probs_with_pauses(30.0, &[(9.0, 9.6)]));
        assert!(live_cuts_of(&short, FRAME * 7, LiveCuts::DEFAULT).is_empty());
        let long = clip(&probs_with_pauses(30.0, &[(9.0, 9.8)]));
        assert_eq!(live_cuts_of(&long, FRAME * 7, LiveCuts::DEFAULT), vec![9.4]);
    }

    #[test]
    fn live_speech_with_no_pause_falls_back_to_the_batch_plan() {
        let pcm = clip(&probs_with_pauses(100.0, &[]));
        assert_eq!(
            live_cuts_of(&pcm, FRAME * 7, LiveCuts::DEFAULT),
            vec![40.0, 80.0]
        );
    }

    #[test]
    fn batch_chunker_is_unchanged_by_the_live_rule() {
        // The same audio, 20 s with a pause: batch never cuts it.
        let pcm = clip(&probs_with_pauses(20.0, &[(9.0, 10.0)]));
        let (mut batch, _) = chunker();
        assert!(batch.push(&pcm[..]).is_empty());
        assert_eq!(batch.finish().len(), 1);
    }

    // ---- left-context decoding ----

    use transcribe_cpp::Word;

    /// A transcript whose words are `(text, t0, t1)`.
    fn said(words: &[(&str, i64, i64)]) -> Transcript {
        let words: Vec<Word> = words
            .iter()
            .map(|&(text, t0_ms, t1_ms)| Word {
                text: text.to_string(),
                t0_ms,
                t1_ms,
                first_token: -1,
                ..Word::default()
            })
            .collect();
        let text = words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Transcript {
            raw_text: text.clone(),
            text,
            words,
            ..Transcript::default()
        }
    }

    fn audio(seconds: f64) -> Vec<f32> {
        vec![0.1; (seconds * RATE as f64) as usize]
    }

    /// Runs `chunks` through a decoder whose engine answers from `script`:
    /// one transcript per call, in order, with times relative to the audio it
    /// was given. Returns the transcripts and the context length of each call.
    fn run_script(
        enabled: bool,
        chunks: &[f64],
        mut script: Vec<Transcript>,
    ) -> (Vec<Transcript>, Vec<usize>) {
        script.reverse();
        let mut calls = Vec::new();
        let mut decoder = ContextDecoder::new(enabled);
        let mut done = Vec::new();
        for &len in chunks {
            decoder
                .push(&mut done, audio(len), |ctx, _chunk| {
                    calls.push(ctx.len());
                    let t = script.pop().expect("one scripted answer per decode");
                    Ok::<_, ()>((t, (ctx.len() * 1000 / RATE) as i64))
                })
                .unwrap();
        }
        (done, calls)
    }

    fn reported_chunk_one() -> Transcript {
        said(&[
            ("Everything", 0, 500),
            ("is", 500, 700),
            ("in", 700, 900),
            ("the", 900, 1000),
            ("assets", 1000, 1500),
            ("folder.", 1500, 1900),
        ])
    }

    #[test]
    fn a_cut_inside_a_sentence_loses_the_period_and_the_capital() {
        // The reported case: "...there. Which is ...?" was one sentence. The
        // second chunk alone reads as a fresh sentence; with 4 s of the first
        // before it, the model writes "there, which is".
        let alone_two = said(&[("Which", 0, 300), ("is", 300, 500), ("Center?", 500, 1200)]);
        let joint = said(&[
            ("assets", 2800, 3300),
            ("folder,", 3300, 3900),
            ("which", 4100, 4400),
            ("is", 4400, 4600),
            ("the", 4600, 4700),
            ("Center.", 4700, 5300),
        ]);
        let (done, calls) = run_script(true, &[6.0, 3.0], vec![reported_chunk_one(), joint]);
        assert_eq!(calls, vec![0, 4 * RATE], "the second chunk has context");
        assert_ne!(done[1].text, alone_two.text);
        assert_eq!(done[0].text, "Everything is in the assets folder,");
        assert_eq!(done[1].text, "which is the Center.");
        assert_eq!(
            join_transcripts(&done.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()),
            "Everything is in the assets folder, which is the Center."
        );
    }

    #[test]
    fn peek_reads_the_next_chunk_as_push_will_and_keeps_nothing() {
        let joint = said(&[
            ("assets", 2800, 3300),
            ("folder,", 3300, 3900),
            ("which", 4100, 4400),
            ("is", 4400, 4600),
            ("the", 4600, 4700),
            ("Center.", 4700, 5300),
        ]);
        let mut decoder = ContextDecoder::new(true);
        let mut done = Vec::new();
        let answer = |t: &Transcript| {
            let t = t.clone();
            move |ctx: &[f32], _chunk: Vec<f32>| {
                Ok::<_, ()>((t.clone(), (ctx.len() * 1000 / RATE) as i64))
            }
        };
        decoder
            .push(&mut done, audio(6.0), answer(&reported_chunk_one()))
            .unwrap();
        let mut contexts = Vec::new();
        let (own, prev) = decoder
            .peek(&done, audio(3.0), |ctx, chunk| {
                contexts.push(ctx.len());
                answer(&joint)(ctx, chunk)
            })
            .unwrap();
        assert_eq!(
            contexts,
            vec![4 * RATE],
            "the preview gets the same context"
        );
        assert_eq!(own.text, "which is the Center.");
        assert_eq!(
            own.words[0].t0_ms, 100,
            "times count from the chunk's start"
        );
        assert_eq!(prev.as_deref(), Some("Everything is in the assets folder,"));
        assert_eq!(
            done[0].text, "Everything is in the assets folder.",
            "unchanged"
        );

        decoder.push(&mut done, audio(3.0), answer(&joint)).unwrap();
        assert_eq!(done[1].text, own.text);
        assert_eq!(done[0].text, prev.unwrap());
    }

    /// The preview of the piece after a cut reads as the final decode of it,
    /// with a real model. Cuts `GW_WAV` at `GW_CUT` seconds.
    #[test]
    #[ignore = "needs a model file and a speech clip: GW_MODEL, GW_WAV, GW_CUT"]
    fn real_model_peek_matches_the_final_decode() {
        let var = |name| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let pcm: Vec<f32> = hound::WavReader::open(var("GW_WAV"))
            .expect("read GW_WAV")
            .samples::<i16>()
            .map(|s| s.expect("sample") as f32 / 32768.0)
            .collect();
        let cut = (var("GW_CUT").parse::<f64>().expect("GW_CUT seconds") * RATE as f64) as usize;
        let model = transcribe_cpp::Model::load(var("GW_MODEL")).expect("load GW_MODEL");
        let mut session = model.session().expect("session");
        let options = transcribe_cpp::RunOptions::default();
        let mut decode = |ctx: &[f32], chunk: Vec<f32>| {
            let joined = [ctx, &chunk].concat();
            let t = session.run(&joined, &options).expect("decode");
            Ok::<_, ()>((t, (ctx.len() * 1000 / RATE) as i64))
        };
        let mut decoder = ContextDecoder::new(true);
        let mut done = Vec::new();
        decoder
            .push(&mut done, pcm[..cut].to_vec(), &mut decode)
            .unwrap();
        let alone = decode(&[], pcm[cut..].to_vec()).unwrap().0.text;
        let (peeked, _) = decoder
            .peek(&done, pcm[cut..].to_vec(), &mut decode)
            .unwrap();
        decoder
            .push(&mut done, pcm[cut..].to_vec(), &mut decode)
            .unwrap();
        println!("alone (old preview): {alone}");
        println!("peek (new preview):  {}", peeked.text);
        println!("final:               {}", done[1].text);
        assert_eq!(peeked.text, done[1].text);
    }

    #[test]
    fn peek_with_nothing_before_decodes_alone() {
        let decoder = ContextDecoder::new(true);
        let mut contexts = Vec::new();
        let (own, prev) = decoder
            .peek(&[], audio(3.0), |ctx, _| {
                contexts.push(ctx.len());
                Ok::<_, ()>((reported_chunk_one(), 0))
            })
            .unwrap();
        assert_eq!(contexts, vec![0]);
        assert_eq!(own.text, reported_chunk_one().text);
        assert_eq!(prev, None);
    }

    #[test]
    fn a_period_with_no_comma_is_just_dropped() {
        let joint = said(&[
            ("folder", 2800, 3900),
            ("which", 4100, 4400),
            ("is", 4400, 4600),
        ]);
        let (done, _) = run_script(true, &[6.0, 3.0], vec![reported_chunk_one(), joint]);
        assert_eq!(done[0].text, "Everything is in the assets folder");
        assert_eq!(done[1].text, "which is");
    }

    #[test]
    fn a_true_sentence_break_is_kept() {
        let joint = said(&[
            ("folder.", 2800, 3900),
            ("Which", 4100, 4400),
            ("is", 4400, 4600),
            ("it?", 4600, 5000),
        ]);
        let (done, _) = run_script(true, &[6.0, 3.0], vec![reported_chunk_one(), joint]);
        assert_eq!(done[0].text, "Everything is in the assets folder.");
        assert_eq!(done[1].text, "Which is it?");
    }

    #[test]
    fn a_question_mark_is_kept_when_the_joint_decode_has_it_too() {
        let first = said(&[("Is", 0, 200), ("it", 200, 400), ("ready?", 400, 900)]);
        let joint = said(&[("ready?", 500, 900), ("Good.", 2200, 2600)]);
        let (done, _) = run_script(true, &[2.0, 2.0], vec![first, joint]);
        assert_eq!(done[0].text, "Is it ready?");
        assert_eq!(done[1].text, "Good.");
    }

    #[test]
    fn a_question_mark_goes_when_the_joint_decode_has_no_sentence_end() {
        let first = said(&[("Is", 0, 200), ("it", 200, 400), ("ready?", 400, 900)]);
        let joint = said(&[
            ("ready", 500, 900),
            ("or", 2200, 2400),
            ("not.", 2400, 2800),
        ]);
        let (done, _) = run_script(true, &[2.0, 2.0], vec![first, joint]);
        assert_eq!(done[0].text, "Is it ready");
    }

    #[test]
    fn an_ellipsis_is_left_alone() {
        let first = said(&[("Well...", 0, 900)]);
        let joint = said(&[("Well", 500, 900), ("maybe.", 1200, 1700)]);
        let (done, _) = run_script(true, &[1.0, 1.0], vec![first, joint]);
        assert_eq!(done[0].text, "Well...");
    }

    #[test]
    fn a_word_on_the_boundary_belongs_to_the_side_holding_its_midpoint() {
        // The context is 2 s. "and" spans 1.8-2.2 s (midpoint 2.0 s, own);
        // "so" spans 1.5-2.1 s (midpoint 1.8 s, context).
        let first = said(&[("one", 0, 500), ("so.", 1000, 2000)]);
        let joint = said(&[
            ("so", 1500, 2100),
            ("and", 1800, 2200),
            ("then", 2300, 2700),
        ]);
        let (done, _) = run_script(true, &[2.0, 2.0], vec![first, joint]);
        assert_eq!(done[1].text, "and then");
        assert_eq!(
            done[0].text, "one so",
            "so has no sentence end in the joint"
        );
    }

    #[test]
    fn the_previous_chunks_words_are_never_replaced() {
        let first = said(&[("lets", 0, 400), ("go.", 400, 900)]);
        let joint = said(&[("let's", 0, 400), ("go", 400, 900), ("home.", 1200, 1700)]);
        let (done, _) = run_script(true, &[1.0, 2.0], vec![first, joint]);
        assert_eq!(done[0].text, "lets go");
        assert_eq!(done[1].text, "home.");
    }

    #[test]
    fn unspaced_scripts_keep_the_plain_join() {
        let first = said(&[("今天天气很好。", 0, 900)]);
        let second = said(&[("我们去公园吧。", 0, 900)]);
        let (done, calls) = run_script(true, &[1.0, 1.0], vec![first, second]);
        assert_eq!(calls, vec![0, 0], "no context after unspaced text");
        assert_eq!(
            join_transcripts(&done.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()),
            "今天天气很好。我们去公园吧。"
        );
        // A joint decode that turns out unspaced is not used either.
        let first = said(&[("It is.", 0, 900)]);
        let joint = said(&[("It", 0, 300), ("is", 300, 600), ("今天", 1200, 1800)]);
        let alone = said(&[("今天", 0, 600)]);
        let (done, calls) = run_script(true, &[1.0, 1.0], vec![first, joint, alone]);
        assert_eq!(calls, vec![0, RATE, 0]);
        assert_eq!(done[0].text, "It is.");
        assert_eq!(done[1].text, "今天");
    }

    #[test]
    fn a_model_without_word_times_decodes_every_chunk_alone() {
        let plain = |t: &str| Transcript {
            text: t.to_string(),
            raw_text: t.to_string(),
            ..Transcript::default()
        };
        // Chunk 2: the joint decode has text and no words, so it is decoded
        // again alone. Chunk 3 never asks for context.
        let script = vec![
            plain("One."),
            plain("One. Two."),
            plain("Two."),
            plain("Three."),
        ];
        let (done, calls) = run_script(true, &[1.0, 1.0, 1.0], script);
        assert_eq!(calls, vec![0, RATE, 0, 0]);
        let texts: Vec<_> = done.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["One.", "Two.", "Three."]);
        assert_eq!(chunk_timings(&done), None, "no word times to replay with");
    }

    #[test]
    fn a_silent_chunk_does_not_switch_context_off() {
        let script = vec![
            said(&[("Hi.", 0, 400)]),
            Transcript::default(),    // chunk 2 with context
            Transcript::default(),    // chunk 2 alone
            said(&[("Yo.", 0, 400)]), // chunk 3: no text before it, no context
            said(&[("Yo", 0, 400), ("again.", 1200, 1700)]),
        ];
        let (_, calls) = run_script(true, &[1.0, 1.0, 1.0, 1.0], script);
        assert_eq!(calls, vec![0, RATE, 0, 0, RATE]);
    }

    #[test]
    fn context_is_clamped_to_the_previous_chunk() {
        assert_eq!(context_tail(&audio(10.0)).len(), 4 * RATE);
        assert_eq!(context_tail(&audio(1.5)).len(), RATE * 3 / 2);
        assert!(context_tail(&[]).is_empty());
        let first = said(&[("Short.", 0, 400)]);
        let joint = said(&[("Short", 0, 400), ("one.", 2000, 2400)]);
        let (_, calls) = run_script(true, &[1.5, 2.0], vec![first, joint]);
        assert_eq!(calls, vec![0, RATE * 3 / 2]);
    }

    #[test]
    fn disabled_context_decodes_every_chunk_alone() {
        let (done, calls) = run_script(
            false,
            &[1.0, 1.0],
            vec![said(&[("A.", 0, 400)]), said(&[("B.", 0, 400)])],
        );
        assert_eq!(calls, vec![0, 0]);
        assert_eq!(done[0].text, "A.");
        assert_eq!(done[1].text, "B.");
    }

    #[test]
    fn chunk_times_are_absolute_and_monotonic() {
        // Three chunks of 5, 6 and 7 s; the later two decode with context.
        let c1 = said(&[("one", 100, 600), ("two.", 900, 4900)]);
        let c2 = said(&[
            ("one", 0, 500),
            ("two", 800, 4000),
            ("three", 4400, 4900),
            ("four.", 5200, 9800),
        ]);
        let c3 = said(&[
            ("three", 0, 500),
            ("four", 800, 3900),
            ("five", 4300, 4800),
            ("six.", 5000, 10_500),
        ]);
        let (done, calls) = run_script(true, &[5.0, 6.0, 7.0], vec![c1, c2, c3]);
        assert_eq!(calls, vec![0, 4 * RATE, 4 * RATE]);
        assert_eq!(done[0].text, "one two");
        assert_eq!(done[1].text, "three four");
        assert_eq!(done[2].text, "five six.");
        let timings = chunk_timings(&done).unwrap();
        // Chunk 2 starts at 5 s and its context 1 s earlier: its times move by
        // 5000 - 4000.
        assert_eq!(timings[2], (5400, 5900));
        assert_eq!(timings[4], (11_300, 11_800), "chunk 3 starts at 11 s");
        assert_eq!(timings.len(), 6);
        assert!(
            timings
                .windows(2)
                .all(|w| w[0].0 <= w[1].0 && w[0].0 <= w[0].1),
            "monotonic: {timings:?}"
        );
    }

    #[test]
    fn rebased_tokens_follow_their_words() {
        let mut first = said(&[("Hi.", 0, 400)]);
        first.words[0].first_token = 0;
        first.words[0].n_tokens = 1;
        let mut joint = said(&[("Hi", 0, 400), ("there", 1200, 1700), ("you", 1700, 2000)]);
        for (i, (first_token, n)) in [(0, 1), (1, 2), (3, 1)].into_iter().enumerate() {
            joint.words[i].first_token = first_token;
            joint.words[i].n_tokens = n;
        }
        joint.tokens = (0..4)
            .map(|i| transcribe_cpp::Token {
                text: format!("t{i}"),
                t0_ms: i as i64 * 400,
                t1_ms: i as i64 * 400 + 400,
                word_index: [0, 1, 1, 2][i],
                ..transcribe_cpp::Token::default()
            })
            .collect();
        let (done, _) = run_script(true, &[1.0, 1.0], vec![first, joint]);
        let own = &done[1];
        assert_eq!(own.tokens.len(), 3);
        assert_eq!(own.words[0].first_token, 0);
        assert_eq!(own.words[1].first_token, 2);
        assert_eq!(own.tokens[0].word_index, 0);
        assert_eq!(own.tokens[2].word_index, 1);
        assert_eq!(own.tokens[0].t0_ms, 400 + 1000 - 1000);
    }
}
