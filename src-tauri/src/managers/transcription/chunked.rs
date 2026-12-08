//! Decoding audio in pieces cut at pauses. A live recording and a stored clip
//! share it: both are cut at the same places and decoded the same way, each
//! piece with the tail of the previous one in front of it as context.

use std::time::Instant;

use log::{debug, info};
use transcribe_cpp::{RunOptions, Transcript};

use super::events::emit_stream_text;
use super::outcome::chunk_confidences;
use super::preview::{preview_text, OpenWindow};
use super::setup::{echoes_vocabulary, RunSetup};
use super::TranscriptionManager;
use crate::audio_toolkit::chunking::{join_transcripts, Chunker, ContextDecoder, LiveCuts};
use crate::audio_toolkit::pauses::{trim_edge_silence, MAX_PAUSE_MS};
use crate::audio_toolkit::text::word_confidences;
use crate::engine_supervisor::{CancelMark, EngineError, LoadedInfo};
use crate::language_detection::Plan;
use crate::managers::audio::create_detector;
use crate::settings::{get_settings, AppSettings, VadBackend};

const RATE: f64 = 16_000.0;

/// The run setup of a chunked decode: ready now (a stored clip) or waiting for
/// the first piece's audio to pick the language (a live recording).
pub(super) enum ChunkSetup {
    Pending(Box<PendingSetup>),
    Ready(Box<RunSetup>),
}

/// What it takes to build a setup that is still waiting on audio.
pub(super) struct PendingSetup {
    pub(super) settings: AppSettings,
    pub(super) plan: Plan,
    pub(super) info: LoadedInfo,
}

impl PendingSetup {
    fn build(&self, tm: &TranscriptionManager, audio: &[f32]) -> RunSetup {
        tm.resolve_setup(&self.info, &self.settings, &self.plan, audio)
    }
}

impl ChunkSetup {
    /// The setup, built from `audio` first if it was still waiting.
    fn settle(&mut self, tm: &TranscriptionManager, audio: &[f32]) -> &RunSetup {
        if let ChunkSetup::Pending(waiting) = self {
            let built = waiting.build(tm, audio);
            *self = ChunkSetup::Ready(Box::new(built));
        }
        match self {
            ChunkSetup::Ready(ready) => ready,
            ChunkSetup::Pending(_) => unreachable!("settled above"),
        }
    }
}

/// The setup a preview uses: the real one once settled, else one built on
/// first need from the open audio so the first piece still picks its language
/// from its own audio.
fn setup_for_preview<'s>(
    tm: &TranscriptionManager,
    real: &'s ChunkSetup,
    stand_in: &'s mut Option<RunSetup>,
    open_audio: &[f32],
) -> &'s RunSetup {
    match real {
        ChunkSetup::Ready(ready) => ready,
        ChunkSetup::Pending(waiting) => {
            stand_in.get_or_insert_with(|| waiting.build(tm, open_audio))
        }
    }
}

/// Cuts audio at pauses as it arrives and decodes each piece once its cut is
/// certain, so a recording has only its last piece left when it stops.
pub(super) struct ChunkedDecode<'a> {
    chunker: Chunker,
    setup: ChunkSetup,
    model_id: String,
    tm: &'a TranscriptionManager,
    /// A single cancel halts the run of every piece.
    mark: CancelMark,
    done: Vec<Transcript>,
    /// Decodes each piece with the end of the one before it as context.
    context: ContextDecoder,
    /// The setup previews use while the real one waits; built once.
    preview_setup: Option<RunSetup>,
    /// The sliding window and stable text of the open piece's preview.
    preview_window: OpenWindow,
    /// The first run that failed or was cancelled. Nothing is decoded after.
    failure: Option<EngineError>,
}

impl<'a> ChunkedDecode<'a> {
    fn assemble(
        tm: &'a TranscriptionManager,
        chunker: Chunker,
        model_id: &str,
        setup: ChunkSetup,
        mark: CancelMark,
    ) -> Self {
        ChunkedDecode {
            chunker,
            setup,
            model_id: model_id.to_owned(),
            tm,
            mark,
            done: Vec::new(),
            context: ContextDecoder::new(true),
            preview_setup: None,
            preview_window: OpenWindow::default(),
            failure: None,
        }
    }

    /// The scorer is only built if the audio turns out long enough to cut.
    fn scorer_factory(
        tm: &TranscriptionManager,
        backend: VadBackend,
    ) -> crate::audio_toolkit::chunking::MakeScorer {
        let app = tm.app_handle.clone();
        Box::new(move || create_detector(backend, &app))
    }

    pub(super) fn new(
        tm: &'a TranscriptionManager,
        model_id: &str,
        vad: VadBackend,
        setup: ChunkSetup,
        mark: CancelMark,
    ) -> Self {
        let chunker = Chunker::new(Self::scorer_factory(tm, vad));
        Self::assemble(tm, chunker, model_id, setup, mark)
    }

    /// A recording's pieces: the first cut falls at a pause once enough audio
    /// is waiting, and each piece is decoded as it is cut.
    pub(super) fn live(
        tm: &'a TranscriptionManager,
        model_id: &str,
        vad: VadBackend,
        setup: ChunkSetup,
        mark: CancelMark,
    ) -> Self {
        let chunker = Chunker::live(Self::scorer_factory(tm, vad), LiveCuts::DEFAULT);
        Self::assemble(tm, chunker, model_id, setup, mark)
    }

    /// Decodes a stored clip in order; every piece's transcript with the setup
    /// the pieces ran with.
    pub(super) fn decode_clip(
        tm: &'a TranscriptionManager,
        audio: Vec<f32>,
        model_id: &str,
        vad: VadBackend,
        setup: ChunkSetup,
        mark: CancelMark,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let mut run = Self::new(tm, model_id, vad, setup, mark);
        run.push(audio);
        run.finish()
    }

    /// Samples pushed so far.
    pub(super) fn samples(&self) -> usize {
        self.chunker.samples()
    }

    /// Pieces decoded so far.
    pub(super) fn decoded(&self) -> usize {
        self.done.len()
    }

    /// Whether a failure already ended the decode; [`finish`](Self::finish)
    /// reports it.
    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Seconds of audio since the last cut: the open piece.
    pub(super) fn open_secs(&self) -> f64 {
        self.chunker.open_audio().len() as f64 / RATE
    }

    /// Decodes the open piece and shows it on the overlay after the pieces
    /// already decoded. Display only: nothing here reaches the final text, and
    /// a failed or cancelled preview shows nothing.
    pub(super) fn show_preview(&mut self) {
        if self.failed() {
            return;
        }
        let open_all = self.chunker.open_audio();
        let open_secs = open_all.len() as f64 / RATE;
        // Only the tail of a long open piece is decoded; the words before it
        // come from the previous preview.
        let start = self.preview_window.start(open_all.len(), self.done.len());
        let open_audio = open_all[start..].to_vec();
        let decoded_secs = open_audio.len() as f64 / RATE;
        let began = Instant::now();
        let setup = setup_for_preview(self.tm, &self.setup, &mut self.preview_setup, &open_audio);
        let (tm, mark, model_id) = (self.tm, self.mark, self.model_id.as_str());
        let options = &setup.run_options;
        // A whole open piece is decoded as the final decode will decode it,
        // with the end of the piece before as context, so the two read alike.
        let decoded = if start == 0 {
            self.context.peek(&self.done, open_audio, |ctx, piece| {
                run_with_context(tm, mark, ctx, piece, options, model_id, true)
            })
        } else {
            tm.decode_preview(mark, open_audio, options, model_id)
                .map(|t| (t, None))
        };
        let Ok((open, joined_prev)) = decoded else {
            return;
        };

        let settings = get_settings(&self.tm.app_handle);
        let mut earlier: Vec<&str> = self.done.iter().map(|t| t.text.as_str()).collect();
        if let (Some(text), Some(last)) = (joined_prev.as_deref(), earlier.last_mut()) {
            *last = text;
        }
        let committed = preview_text(
            join_transcripts(&earlier),
            &chunk_confidences(&self.done),
            &settings,
            setup,
        );
        let (raw_open, confidences) = self.preview_window.merge(
            start,
            &open.text,
            &word_confidences(&open.words, &open.tokens),
        );
        let tentative = preview_text(raw_open, &confidences, &settings, setup);
        emit_stream_text(&self.tm.app_handle, &committed, &tentative);
        // Word counts only, never the words.
        debug!(
            "Preview decoded in {:?} ({:.1}s open, {:.1}s decoded, {} + {} words)",
            began.elapsed(),
            open_secs,
            decoded_secs,
            committed.split_whitespace().count(),
            tentative.split_whitespace().count()
        );
    }

    /// Adds audio, decoding each piece it makes certain.
    pub(super) fn push(&mut self, pcm: Vec<f32>) {
        if self.failed() {
            return;
        }
        let cut = self.chunker.push(pcm);
        self.decode(cut);
    }

    /// Decodes what is left. Every piece's transcript in order and the setup
    /// they ran with, or the run that failed or was cancelled.
    pub(super) fn finish(mut self) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        if !self.failed() {
            let rest = self.chunker.finish();
            self.decode(rest);
        }
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        if self.done.len() > 1 {
            info!(
                "Decoded {:.1}s of audio in {} chunks",
                self.samples() as f64 / RATE,
                self.done.len()
            );
        }
        // With no piece at all (no audio) a setup is still needed to finish.
        self.setup.settle(self.tm, &[]);
        match self.setup {
            ChunkSetup::Ready(setup) => Ok((self.done, *setup)),
            ChunkSetup::Pending(_) => unreachable!("settled above"),
        }
    }

    fn decode(&mut self, pieces: Vec<Vec<f32>>) {
        for piece in pieces {
            if self.failed() {
                return;
            }
            // The first piece picks the language for every piece.
            let options = self.setup.settle(self.tm, &piece).run_options.clone();
            let audio_secs = piece.len() as f64 / RATE;
            let began = Instant::now();
            let (tm, mark, model_id) = (self.tm, self.mark, self.model_id.as_str());
            let outcome = self.context.push(&mut self.done, piece, |ctx, piece| {
                run_with_context(tm, mark, ctx, piece, &options, model_id, false)
            });
            match outcome {
                Ok(()) => {
                    // Floored so a near-instant decode reports a large
                    // factor instead of infinity.
                    let took = began.elapsed().as_secs_f64().max(1e-6);
                    info!(
                        "Decoded long-form chunk {} ({:.1}s of audio) in {:.2}s ({:.0}x real time)",
                        self.done.len(),
                        audio_secs,
                        took,
                        audio_secs / took
                    );
                }
                Err(e) => {
                    info!("Chunk decoding stopped: {}", e);
                    self.failure = Some(e);
                }
            }
        }
    }
}

/// Decodes `chunk` with `ctx`, the end of the chunk before it, ahead of it,
/// and says how many milliseconds of the audio decoded came before the chunk.
/// The silence on each side of the join is cut to half the longest pause a
/// decode sees, so the cut reads as the pause it was and not as a sentence
/// end. Each part is capped on its own, so that count is exact. With no
/// context this is a plain decode. A `preview` decode runs at low priority
/// when saving power, as its text only feeds the overlay.
fn run_with_context(
    tm: &TranscriptionManager,
    mark: CancelMark,
    ctx: &[f32],
    chunk: Vec<f32>,
    run_options: &RunOptions,
    model_id: &str,
    preview: bool,
) -> Result<(Transcript, i64), EngineError> {
    if ctx.is_empty() {
        let plain = match preview {
            true => tm.decode_preview(mark, chunk, run_options, model_id)?,
            false => tm.decode_run(mark, chunk, run_options, model_id)?,
        };
        return Ok((plain, 0));
    }
    tm.mark_used();
    let lead = tm.cap_pauses(tm.trim_join_silence(ctx.to_vec(), false));
    let ctx_ms = (lead.len() / 16) as i64;
    let follow = tm.cap_pauses(tm.trim_join_silence(chunk, true));
    let joined = [lead, follow].concat();

    let options = run_options.clone();
    let ran = match preview && crate::helpers::saver::current().saving() {
        true => tm.engine.transcribe_preview_since(mark, joined, options),
        false => tm.engine.transcribe_since(mark, joined, options),
    };
    let mut transcript = ran.inspect_err(|e| tm.note_failed_run(model_id, e))?;
    if echoes_vocabulary(&transcript.text, &run_options.vocabulary) {
        transcript.text.clear();
        transcript.words.clear();
    }
    Ok((transcript, ctx_ms))
}

impl TranscriptionManager {
    /// `pcm` with the silence at the join of a context decode (its end, or
    /// with `start` its start) cut to half of `MAX_PAUSE_MS`. Any failure
    /// leaves the audio as it was.
    fn trim_join_silence(&self, pcm: Vec<f32>, start: bool) -> Vec<f32> {
        if !get_settings(&self.app_handle).vad_enabled {
            return pcm;
        }
        let Ok((probs, frame)) = self.score_speech(&pcm) else {
            return pcm;
        };
        let half = (MAX_PAUSE_MS * 16 / 2) as usize;
        let (keep_start, keep_end) = match start {
            true => (half, usize::MAX),
            false => (usize::MAX, half),
        };
        trim_edge_silence(&pcm, &probs, frame, keep_start, keep_end)
    }
}
