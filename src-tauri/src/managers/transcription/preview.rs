//! When a live preview of the open chunk is decoded, for models that cannot
//! stream: every so often while speech arrives, never while chunk work waits.

use std::time::{Duration, Instant};

use super::postprocess::post_process_transcription_text;
use super::setup::RunSetup;
use crate::settings::AppSettings;

/// Least time between two previews.
const INTERVAL: Duration = Duration::from_millis(700);
/// The same after a quick preview, so words keep arriving steadily on a
/// machine that decodes them fast.
const FAST_INTERVAL: Duration = Duration::from_millis(400);
/// A preview that took less than this counts as quick.
const FAST_DECODE: Duration = Duration::from_millis(200);
/// The same when saving power, where each decode costs charge.
const BATTERY_INTERVAL: Duration = Duration::from_millis(1500);
/// A preview may not start until this many times its predecessor's duration
/// has passed since that one ended, so previews take at most a third of the
/// decode time however slow the machine is. Factor 2 is enough because a
/// preview decodes a bounded window (see [`OpenWindow`]), so its cost no
/// longer grows with the open piece and the back-off cannot snowball.
const COOLDOWN_FACTOR: u32 = 2;
/// The cool-down never exceeds this, so one slow decode cannot stall the
/// next preview for seconds. Past 600 ms of decode, previews use a little
/// more than a third of the time (at most 40% at 800 ms) in exchange.
const COOLDOWN_CAP: Duration = Duration::from_millis(1200);
/// A preview decodes at most this much of the open piece's tail, plus
/// [`PREVIEW_OVERLAP_SECS`].
pub(super) const PREVIEW_WINDOW_SECS: f64 = 6.0;
/// Extra audio before the window, so the words at its start can be matched
/// against the previous preview.
pub(super) const PREVIEW_OVERLAP_SECS: f64 = 1.5;
const PREVIEW_RATE: f64 = 16_000.0;
/// Most words of the previous preview's tail tried when matching an overlap.
const MAX_MATCH_WORDS: usize = 24;
/// Most trailing words of the previous preview that may be dropped as revised.
const MAX_REVISED_TAIL: usize = 2;
/// Less open audio than this is too short to show anything.
const MIN_OPEN_SECS: f64 = 0.5;

/// Least time between two preview starts. `last_took_ms` is how long the
/// previous preview took, or `None` when no preview has run yet.
fn interval(saving: bool, last_took_ms: Option<u64>) -> Duration {
    if saving {
        BATTERY_INTERVAL
    } else if last_took_ms.is_some_and(|took| took < FAST_DECODE.as_millis() as u64) {
        FAST_INTERVAL
    } else {
        INTERVAL
    }
}

/// How long after a preview ended the next may start, given its duration.
fn cooldown(last_took: Duration) -> Duration {
    (last_took * COOLDOWN_FACTOR).min(COOLDOWN_CAP)
}

/// What decides whether a preview runs now.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tick {
    /// Time since the last preview ran; `u64::MAX` when none has.
    pub ms_since_last: u64,
    /// Time since the last preview ended; `u64::MAX` when none has.
    pub ms_since_end: u64,
    /// How long the last preview took, in ms; 0 when none has run.
    pub last_took_ms: u64,
    /// Speech frames arrived since the last preview ran.
    pub new_speech: bool,
    /// A chunk decode is queued or running: chunks win.
    pub chunk_pending: bool,
    /// Audio since the last chunk boundary, in seconds.
    pub open_secs: f64,
    pub saving: bool,
}

impl Tick {
    /// Whether a preview has already run in this recording.
    fn ran_before(&self) -> bool {
        self.ms_since_end != u64::MAX
    }
}

/// Run a preview now, or skip this tick.
pub(super) fn should_run(tick: Tick) -> bool {
    tick.new_speech
        && !tick.chunk_pending
        && tick.open_secs >= MIN_OPEN_SECS
        && tick.ms_since_last
            >= interval(tick.saving, tick.ran_before().then_some(tick.last_took_ms)).as_millis()
                as u64
        && tick.ms_since_end
            >= cooldown(Duration::from_millis(tick.last_took_ms)).as_millis() as u64
}

/// A preview's text with the final text's cheap deterministic fixes: script,
/// dictionary aliases and custom words, fillers. No model cleanup.
///
/// Numbers stay as spoken words: whether "one two three" is a code ("123") or a
/// list depends on punctuation the model keeps revising mid-sentence, so
/// formatting them here makes the preview flip between words and digits. The
/// final text formats them once, from the whole recording.
pub(super) fn preview_text(raw: String, settings: &AppSettings, setup: &RunSetup) -> String {
    let mut settings = settings.clone();
    settings.number_format.enabled = false;
    post_process_transcription_text(
        raw,
        &settings,
        setup.custom_words_prompted(),
        &[],
        &setup.output_language(&settings, None),
        &setup.languages,
    )
    .text
}

/// The words of `text` with edge punctuation and case ignored, for matching.
fn norm(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// The previous preview's raw text with `window`, the text of a later decode of
/// the open piece's tail, stitched on. The longest run of words that ends the
/// previous text (ignoring up to [`MAX_REVISED_TAIL`] words the model may have
/// revised) and starts the window is kept once, from the window; earlier words
/// stay as the previous preview had them. With no match the window is appended.
pub(super) fn stitch(prev: &str, window: &str) -> String {
    let p: Vec<&str> = prev.split_whitespace().collect();
    let w: Vec<&str> = window.split_whitespace().collect();
    if w.is_empty() {
        return prev.to_owned();
    }
    if p.is_empty() {
        return window.trim().to_owned();
    }
    let pn: Vec<String> = p.iter().map(|x| norm(x)).collect();
    let wn: Vec<String> = w.iter().map(|x| norm(x)).collect();
    // (words matched, words of the previous text kept)
    let mut best: Option<(usize, usize)> = None;
    for trim in 0..=MAX_REVISED_TAIL.min(p.len() - 1) {
        let end = p.len() - trim;
        let most = end.min(wn.len()).min(MAX_MATCH_WORDS);
        for k in (1..=most).rev() {
            if pn[end - k..end] == wn[..k] {
                if best.is_none_or(|(bk, _)| k > bk) {
                    best = Some((k, end - k));
                }
                break;
            }
        }
    }
    let kept = best.map_or(p.len(), |(_, kept)| kept);
    let mut out: Vec<&str> = p[..kept].to_vec();
    out.extend(&w);
    out.join(" ")
}

/// The sliding window a preview decodes, and the stable text before it.
/// Display only: nothing here reaches the final transcript.
#[derive(Default)]
pub(super) struct OpenWindow {
    /// The last preview's raw text for the open piece.
    prev: String,
    /// Pieces decoded when `prev` was made; a change means the open piece
    /// restarted.
    pieces: usize,
}

impl OpenWindow {
    /// Where in the open piece (in samples) this preview starts decoding.
    /// Everything when the piece fits the window, else the last window plus
    /// the overlap. `pieces` is how many pieces are decoded; a new one resets
    /// the stable text.
    pub(super) fn start(&mut self, open_len: usize, pieces: usize) -> usize {
        if pieces != self.pieces {
            self.prev.clear();
            self.pieces = pieces;
        }
        let window = (PREVIEW_WINDOW_SECS * PREVIEW_RATE) as usize;
        let overlap = (PREVIEW_OVERLAP_SECS * PREVIEW_RATE) as usize;
        if open_len <= window {
            0
        } else {
            open_len - window - overlap.min(open_len - window)
        }
    }

    /// The raw text for the whole open piece, given the decode that began at
    /// `start`. Remembered as the stable text for the next preview.
    pub(super) fn merge(&mut self, start: usize, decoded: &str) -> String {
        self.prev = if start == 0 {
            decoded.trim().to_owned()
        } else {
            stitch(&self.prev, decoded)
        };
        self.prev.clone()
    }
}

/// One recording's preview schedule.
pub(super) struct PreviewClock {
    /// When the last preview started.
    last_run: Option<Instant>,
    /// When the last preview ended, and how long it took.
    last_end: Option<Instant>,
    last_took: Duration,
    new_speech: bool,
    /// The last feed made a chunk decode run; the next tick skips it.
    chunk_decoded: bool,
    /// What the previews of this recording did, for the log.
    stats: PreviewStats,
}

/// How the previews of one recording were spaced and how long they took.
/// Numbers only; no text.
#[derive(Default)]
struct PreviewStats {
    /// Start-to-start time between consecutive previews, in ms.
    gaps_ms: Vec<u32>,
    /// How long each preview took, in ms.
    decode_ms: Vec<u32>,
}

/// The `pct`th percentile (nearest rank) of `values`, which need not be sorted.
fn percentile(values: &[u32], pct: usize) -> Option<u32> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (pct * sorted.len()).div_ceil(100).max(1);
    Some(sorted[rank - 1])
}

impl PreviewStats {
    fn summary(&self) -> String {
        let ms = |v: Option<u32>| v.map_or_else(|| "n/a".to_owned(), |v| format!("{v}ms"));
        format!(
            "live: previews={} gap_p50={} gap_p90={} gap_max={} decode_p50={} decode_p90={}",
            self.decode_ms.len(),
            ms(percentile(&self.gaps_ms, 50)),
            ms(percentile(&self.gaps_ms, 90)),
            ms(self.gaps_ms.iter().copied().max()),
            ms(percentile(&self.decode_ms, 50)),
            ms(percentile(&self.decode_ms, 90)),
        )
    }
}

impl PreviewClock {
    pub(super) fn new() -> Self {
        Self {
            last_run: None,
            last_end: None,
            last_took: Duration::ZERO,
            new_speech: false,
            chunk_decoded: false,
            stats: PreviewStats::default(),
        }
    }

    /// The one-line log summary of this recording's previews.
    pub(super) fn summary(&self) -> String {
        self.stats.summary()
    }

    /// A speech frame was fed; `chunk_decoded` if it made a chunk decode run.
    pub(super) fn note_feed(&mut self, chunk_decoded: bool) {
        self.new_speech = true;
        self.chunk_decoded |= chunk_decoded;
    }

    /// How long until a preview is due, when only the interval and the
    /// cool-down hold it back. `None`: nothing to wait for; the next feed
    /// decides.
    pub(super) fn wait(&self, saving: bool) -> Option<Duration> {
        self.wait_at(Instant::now(), saving)
    }

    fn wait_at(&self, now: Instant, saving: bool) -> Option<Duration> {
        if !self.new_speech {
            return None;
        }
        let since = now.saturating_duration_since(self.last_run?);
        let took_ms = self.last_end.map(|_| self.last_took.as_millis() as u64);
        let interval_left = interval(saving, took_ms).saturating_sub(since);
        let cooldown_left = self.last_end.map_or(Duration::ZERO, |end| {
            cooldown(self.last_took).saturating_sub(now.saturating_duration_since(end))
        });
        let left = interval_left.max(cooldown_left);
        (!left.is_zero()).then_some(left)
    }

    /// The facts for this tick. Previews run on the one worker thread that
    /// decodes chunks, so a preview never overlaps another decode.
    pub(super) fn tick(&mut self, open_secs: f64, saving: bool) -> Tick {
        self.tick_at(Instant::now(), open_secs, saving)
    }

    fn tick_at(&mut self, now: Instant, open_secs: f64, saving: bool) -> Tick {
        let ms = |at: Option<Instant>| {
            at.map_or(u64::MAX, |at| {
                now.saturating_duration_since(at).as_millis() as u64
            })
        };
        Tick {
            ms_since_last: ms(self.last_run),
            ms_since_end: ms(self.last_end),
            last_took_ms: self.last_took.as_millis() as u64,
            new_speech: self.new_speech,
            chunk_pending: std::mem::take(&mut self.chunk_decoded),
            open_secs,
            saving,
        }
    }

    /// A preview that started at `started` ran and has just ended.
    pub(super) fn ran(&mut self, started: Instant) {
        self.ran_at(started, Instant::now());
    }

    fn ran_at(&mut self, started: Instant, ended: Instant) {
        if let Some(prev) = self.last_run {
            let gap = started.saturating_duration_since(prev);
            self.stats.gaps_ms.push(gap.as_millis() as u32);
        }
        let took = ended.saturating_duration_since(started);
        self.stats.decode_ms.push(took.as_millis() as u32);
        self.last_run = Some(started);
        self.last_end = Some(ended);
        self.last_took = ended.saturating_duration_since(started);
        self.new_speech = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn due() -> Tick {
        Tick {
            ms_since_last: 800,
            ms_since_end: 800,
            last_took_ms: 300,
            new_speech: true,
            chunk_pending: false,
            open_secs: 3.0,
            saving: false,
        }
    }

    #[test]
    fn runs_when_everything_allows_it() {
        assert!(should_run(due()));
    }

    #[test]
    fn first_preview_has_no_wait() {
        let first = Tick {
            ms_since_last: u64::MAX,
            ..due()
        };
        assert!(should_run(first));
    }

    #[test]
    fn waits_out_the_interval() {
        assert!(!should_run(Tick {
            ms_since_last: 699,
            ..due()
        }));
        assert!(should_run(Tick {
            ms_since_last: 700,
            ..due()
        }));
    }

    #[test]
    fn battery_stretches_the_interval() {
        let saving = Tick {
            saving: true,
            ..due()
        };
        assert!(!should_run(Tick {
            ms_since_last: 1499,
            ..saving
        }));
        assert!(should_run(Tick {
            ms_since_last: 1500,
            ..saving
        }));
    }

    #[test]
    fn skips_without_new_speech() {
        assert!(!should_run(Tick {
            new_speech: false,
            ..due()
        }));
    }

    #[test]
    fn chunk_work_wins() {
        assert!(!should_run(Tick {
            chunk_pending: true,
            ..due()
        }));
    }

    #[test]
    fn skips_short_open_audio() {
        assert!(!should_run(Tick {
            open_secs: 0.49,
            ..due()
        }));
        assert!(should_run(Tick {
            open_secs: 0.5,
            ..due()
        }));
    }

    #[test]
    fn clock_waits_only_for_the_interval() {
        let mut clock = PreviewClock::new();
        assert_eq!(clock.wait(false), None);
        clock.note_feed(false);
        assert_eq!(clock.wait(false), None, "no preview yet: next feed decides");
        clock.ran(Instant::now());
        assert_eq!(clock.wait(false), None, "no new speech since");
        clock.note_feed(false);
        assert!(clock.wait(false).is_some_and(|d| d <= INTERVAL));
    }

    #[test]
    fn chunk_decode_skips_one_tick() {
        let mut clock = PreviewClock::new();
        clock.note_feed(true);
        assert!(clock.tick(3.0, false).chunk_pending);
        assert!(!clock.tick(3.0, false).chunk_pending);
    }

    #[test]
    fn slow_preview_pushes_the_next_one_back() {
        let t0 = Instant::now();
        let mut clock = PreviewClock::new();
        clock.note_feed(false);
        // A 400 ms preview: the next may not start until 800 ms after it ended.
        clock.ran_at(t0, t0 + Duration::from_millis(400));
        clock.note_feed(false);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert!(!should_run(clock.tick_at(at(1199), 3.0, false)));
        assert!(should_run(clock.tick_at(at(1200), 3.0, false)));
        assert_eq!(
            clock.wait_at(at(1000), false),
            Some(Duration::from_millis(200))
        );
        assert_eq!(clock.wait_at(at(1200), false), None);
    }

    #[test]
    fn cooldown_is_capped() {
        let t0 = Instant::now();
        let mut clock = PreviewClock::new();
        clock.note_feed(false);
        // A 2.7 s spike would have meant 5.4 s of cool-down; it is 1.2 s.
        clock.ran_at(t0, t0 + Duration::from_millis(2700));
        clock.note_feed(false);
        let after = |ms: u64| t0 + Duration::from_millis(2700 + ms);
        assert!(!should_run(clock.tick_at(after(1199), 3.0, false)));
        assert!(should_run(clock.tick_at(after(1200), 3.0, false)));
        assert_eq!(
            clock.wait_at(after(200), false),
            Some(Duration::from_millis(1000))
        );
        assert_eq!(cooldown(Duration::from_secs(60)), COOLDOWN_CAP);
        assert_eq!(
            cooldown(Duration::from_millis(500)),
            Duration::from_millis(1000)
        );
    }

    #[test]
    fn quick_preview_allows_the_short_interval() {
        let t0 = Instant::now();
        let mut clock = PreviewClock::new();
        clock.ran_at(t0, t0 + Duration::from_millis(150));
        clock.note_feed(false);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Interval 400 ms from the start, cool-down 300 ms from the end: the
        // later of the two is 450 ms, so never over a third of the time.
        assert!(!should_run(clock.tick_at(at(449), 3.0, false)));
        assert!(should_run(clock.tick_at(at(450), 3.0, false)));
        assert_eq!(
            clock.wait_at(at(200), false),
            Some(Duration::from_millis(250))
        );
    }

    #[test]
    fn short_interval_is_for_decodes_under_200_ms() {
        let quick = Tick {
            ms_since_last: 400,
            ms_since_end: 400,
            last_took_ms: 199,
            ..due()
        };
        assert!(should_run(quick));
        let not_quick = Tick {
            last_took_ms: 200,
            ..quick
        };
        assert!(!should_run(not_quick), "200 ms keeps the 700 ms interval");
        assert!(should_run(Tick {
            ms_since_last: 700,
            ms_since_end: 700,
            ..not_quick
        }));
    }

    #[test]
    fn battery_keeps_its_interval_after_a_quick_preview() {
        let saving = Tick {
            saving: true,
            ms_since_last: 1499,
            ms_since_end: 1499,
            last_took_ms: 50,
            ..due()
        };
        assert!(!should_run(saving));
        assert!(should_run(Tick {
            ms_since_last: 1500,
            ..saving
        }));
        // The cool-down rule still applies on battery, capped like the rest.
        assert!(!should_run(Tick {
            ms_since_last: 5000,
            ms_since_end: 1199,
            last_took_ms: 3000,
            ..saving
        }));
        assert!(should_run(Tick {
            ms_since_last: 5000,
            ms_since_end: 1200,
            last_took_ms: 3000,
            ..saving
        }));
    }

    // --- Whole-schedule simulations on a virtual clock -------------------

    /// When each preview started and ended, in ms from the first tick.
    struct Sim {
        starts: Vec<u64>,
        ends: Vec<u64>,
    }

    impl Sim {
        /// Longest idle stretch the scheduler imposed: from a preview's end to
        /// the next one's start.
        fn max_idle_ms(&self) -> u64 {
            self.starts
                .iter()
                .skip(1)
                .zip(&self.ends)
                .map(|(start, end)| start - end)
                .max()
                .unwrap_or(0)
        }

        /// Share of the wall time the previews were decoding.
        fn duty(&self) -> f64 {
            let busy: u64 = self.starts.iter().zip(&self.ends).map(|(s, e)| e - s).sum();
            let span = self.ends.last().copied().unwrap_or(0) - self.starts[0];
            busy as f64 / span as f64
        }
    }

    /// Speech never stops; ticks come every 10 ms while the worker is idle.
    /// `decode_ms(i)` is how long preview `i` takes.
    fn simulate(decode_ms: impl Fn(usize) -> u64, wall_ms: u64, saving: bool) -> Sim {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut clock = PreviewClock::new();
        let mut sim = Sim {
            starts: vec![],
            ends: vec![],
        };
        let mut now = 0;
        while now < wall_ms {
            clock.note_feed(false);
            if should_run(clock.tick_at(at(now), 3.0, saving)) {
                let end = now + decode_ms(sim.starts.len());
                clock.ran_at(at(now), at(end));
                sim.starts.push(now);
                sim.ends.push(end);
                now = end;
            } else {
                now += 10;
            }
        }
        sim
    }

    const WALL_MS: u64 = 120_000;

    #[test]
    fn steady_150_ms_decodes_flow_and_stay_light() {
        let sim = simulate(|_| 150, WALL_MS, false);
        assert!(sim.max_idle_ms() < 1900, "idle {}", sim.max_idle_ms());
        assert!(sim.duty() <= 0.34, "duty {}", sim.duty());
        // Every 450 ms: previews are about twice as frequent as before.
        assert!(sim.starts.len() > 250, "{} previews", sim.starts.len());
    }

    #[test]
    fn one_2_7_s_spike_in_steady_200_ms_decodes_recovers_at_once() {
        let sim = simulate(|i| if i == 40 { 2700 } else { 200 }, WALL_MS, false);
        assert!(sim.max_idle_ms() < 1900, "idle {}", sim.max_idle_ms());
        // The stall after the spike is the capped cool-down, not 5.4 s.
        assert!(sim.starts[41] - sim.ends[40] <= 1200 + 10);
        assert!(sim.duty() <= 0.34, "duty {}", sim.duty());
    }

    #[test]
    fn uniformly_slow_800_ms_decodes_never_stall_for_seconds() {
        let sim = simulate(|_| 800, WALL_MS, false);
        assert!(sim.max_idle_ms() < 1900, "idle {}", sim.max_idle_ms());
        // The cap trades the strict third for steadier flow: 800 / 2000.
        assert!(sim.duty() <= 0.41, "duty {}", sim.duty());
    }

    #[test]
    fn battery_schedule_stays_light() {
        let sim = simulate(|_| 150, WALL_MS, true);
        assert!(sim.starts.windows(2).all(|w| w[1] - w[0] >= 1500));
        assert!(sim.duty() <= 0.34, "duty {}", sim.duty());
    }

    #[test]
    fn stats_summary_has_numbers_only() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut clock = PreviewClock::new();
        assert_eq!(
            clock.summary(),
            "live: previews=0 gap_p50=n/a gap_p90=n/a gap_max=n/a decode_p50=n/a decode_p90=n/a"
        );
        for (start, took) in [(0, 100), (1000, 200), (3000, 300), (4000, 400)] {
            clock.ran_at(at(start), at(start + took));
        }
        assert_eq!(
            clock.summary(),
            "live: previews=4 gap_p50=1000ms gap_p90=2000ms gap_max=2000ms decode_p50=200ms decode_p90=400ms"
        );
    }

    const SEC: usize = 16_000;

    #[test]
    fn short_open_piece_decodes_all_of_it() {
        let mut w = OpenWindow::default();
        assert_eq!(w.start(3 * SEC, 0), 0);
        assert_eq!(w.start(6 * SEC, 0), 0);
    }

    #[test]
    fn long_open_piece_decodes_window_plus_overlap() {
        let mut w = OpenWindow::default();
        let open = 20 * SEC;
        let start = w.start(open, 0);
        assert_eq!(open - start, (7.5 * SEC as f64) as usize);
        // Just past the window: the overlap is clamped to what exists.
        assert_eq!(w.start(6 * SEC + 8_000, 0), 0);
    }

    #[test]
    fn stitch_aligns_the_overlap() {
        let prev = "so I went to the market and bought";
        let window = "the market, and bought some apples today";
        assert_eq!(
            stitch(prev, window),
            "so I went to the market, and bought some apples today"
        );
    }

    #[test]
    fn stitch_ignores_case_and_edge_punctuation() {
        assert_eq!(
            stitch("one two Three.", "three, four"),
            "one two three, four"
        );
    }

    #[test]
    fn stitch_tolerates_a_revised_tail() {
        assert_eq!(
            stitch("we met at the pier and", "at the pier then left"),
            "we met at the pier then left"
        );
    }

    #[test]
    fn stitch_without_a_match_appends() {
        assert_eq!(
            stitch("alpha beta", "gamma delta"),
            "alpha beta gamma delta"
        );
        assert_eq!(stitch("", "gamma delta"), "gamma delta");
        assert_eq!(stitch("alpha beta", ""), "alpha beta");
    }

    #[test]
    fn merge_keeps_earlier_words_stable() {
        let mut w = OpenWindow::default();
        let s0 = w.start(5 * SEC, 0);
        assert_eq!(
            w.merge(s0, "one two three four five"),
            "one two three four five"
        );
        let s1 = w.start(10 * SEC, 0);
        assert!(s1 > 0);
        assert_eq!(
            w.merge(s1, "four five six seven"),
            "one two three four five six seven"
        );
    }

    #[test]
    fn a_chunk_cut_resets_the_stable_text() {
        let mut w = OpenWindow::default();
        let s = w.start(5 * SEC, 0);
        w.merge(s, "one two three");
        // A piece was decoded: the open piece restarted, nothing carries over.
        let s = w.start(10 * SEC, 1);
        assert!(s > 0);
        assert_eq!(w.merge(s, "four five"), "four five");
    }
}
