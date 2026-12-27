//! How audio and control reach the streaming worker, and the guards that
//! keep its bookkeeping straight when it exits.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};

use log::warn;

use super::outcome::RunOutcome;
use crate::engine_supervisor::EngineError;

/// What the worker answers a finalize with.
pub(super) type StreamFinalizeReply = Result<Option<RunOutcome>, EngineError>;

/// What a live decode came to, and the id of the model that did it.
pub(super) type LiveReply = Result<Option<(RunOutcome, String)>, EngineError>;

/// Commands sent to the streaming worker thread. Audio frames and the finalize
/// request travel the same channel so FIFO ordering guarantees every fed frame
/// is processed before finalize runs.
pub(super) enum StreamCmd {
    Feed(Vec<f32>),
    /// Flush the live decode and reply with what it decoded, or `None` if
    /// there is no usable live result (caller should fall back to batch
    /// transcription). `Err(Cancelled)` if the finalize itself was cancelled.
    /// `samples` is the whole recording's length, for a chunked decode that
    /// checks it saw it all.
    Finalize {
        reply: mpsc::Sender<LiveReply>,
        samples: usize,
    },
    Cancel,
}

/// One streaming worker's command channel.
pub(super) struct Route {
    pub(super) tx: mpsc::Sender<StreamCmd>,
    /// Set by `cancel_stream`, so the worker drops audio still queued ahead
    /// of the `Cancel` instead of decoding it.
    pub(super) cancelled: Arc<AtomicBool>,
}

/// The two handles `StreamRouter` guards together.
#[derive(Default)]
struct Slots {
    route: Option<Route>,
    /// The cancel flag of the live loop that is running. It outlives the
    /// route, so a cancel that arrives while a finalize waits still lands.
    live_cancel: Option<Arc<AtomicBool>>,
}

/// Routes real-time audio frames to the active streaming worker. Shared between
/// the [`TranscriptionManager`](super::TranscriptionManager) (opens/closes the
/// route) and the audio recorder's per-frame callback (feeds frames). The
/// recorder holds an `Arc<StreamRouter>` directly, so a frame with no stream
/// pending costs a single relaxed atomic load: no Tauri state lookup and no
/// mutex lock.
pub struct StreamRouter {
    slots: Mutex<Slots>,
    /// True while a stream is pending or active (channel is open), so the
    /// audio callback can skip the lock when nothing listens.
    open: AtomicBool,
    /// Stop was asked for on the recording being decoded.
    stopping: AtomicBool,
}

impl StreamRouter {
    pub(super) fn new() -> Self {
        StreamRouter {
            slots: Mutex::new(Slots::default()),
            open: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, Slots> {
        self.slots.lock().unwrap()
    }

    /// Ask the live loop that is running, if any, to drop queued audio and
    /// skip previews.
    pub(super) fn cancel_live(&self) {
        let slots = self.slots();
        if let Some(flag) = &slots.live_cancel {
            flag.store(true, Ordering::Release);
        }
    }

    /// The loop that owns `flag` has exited; a newer loop's flag stays.
    pub(super) fn live_done(&self, flag: &Arc<AtomicBool>) {
        let mut slots = self.slots();
        let is_current = matches!(&slots.live_cancel, Some(held) if Arc::ptr_eq(held, flag));
        if is_current {
            slots.live_cancel = None;
        }
    }

    /// Opens a channel for a new streaming session and returns the receiving
    /// end with the session's cancel flag. The caller makes sure no earlier
    /// channel is still open.
    pub(super) fn open(&self) -> (mpsc::Receiver<StreamCmd>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::channel();
        self.stopping.store(false, Ordering::Release);
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut slots = self.slots();
            slots.route = Some(Route {
                tx,
                cancelled: cancelled.clone(),
            });
            slots.live_cancel = Some(cancelled.clone());
            self.open.store(true, Ordering::Relaxed);
        }
        (rx, cancelled)
    }

    /// Closes the channel to new audio and hands the route to the caller for
    /// its last command.
    pub(super) fn take(&self) -> Option<Route> {
        let mut slots = self.slots();
        self.open.store(false, Ordering::Relaxed);
        slots.route.take()
    }

    /// Closes without a last command, for the worker of `cancelled` that gave
    /// up on its own. A newer worker's channel stays.
    pub(super) fn clear(&self, cancelled: &Arc<AtomicBool>) {
        let mut slots = self.slots();
        if matches!(&slots.route, Some(route) if Arc::ptr_eq(&route.cancelled, cancelled)) {
            slots.route = None;
            self.open.store(false, Ordering::Relaxed);
        }
    }

    /// Hands a 16 kHz frame to the active worker. A single relaxed load when
    /// no stream is pending.
    pub fn feed(&self, frame: &[f32]) {
        if !self.is_open() {
            return;
        }
        let slots = self.slots();
        if let Some(route) = &slots.route {
            let _ = route.tx.send(StreamCmd::Feed(frame.to_vec()));
        }
    }

    /// Stop was asked for; audio may still arrive until the finalize.
    pub(super) fn request_stop(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    pub(super) fn stop_requested(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    /// Whether a stream is pending or active.
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }
}

/// Clears the `is_loading` flag and wakes waiters when dropped, so the flag
/// resets on every exit path, panics included.
pub struct LoadingGuard {
    pub(super) is_loading: Arc<Mutex<bool>>,
    pub(super) loading_condvar: Arc<Condvar>,
}

impl Drop for LoadingGuard {
    fn drop(&mut self) {
        // A panic inside Drop aborts the process, so a poisoned lock is
        // recovered rather than unwrapped.
        let mut flag = self.is_loading.lock().unwrap_or_else(|poisoned| {
            warn!("is_loading was poisoned by an earlier panic; recovered in LoadingGuard::drop");
            poisoned.into_inner()
        });
        *flag = false;
        self.loading_condvar.notify_all();
    }
}

/// Resets the streaming worker's flags however the worker exits (return or an
/// unwinding panic). The id keeps an old worker from clearing a newer one's
/// state if a start/finalize race ever slips through.
pub(super) struct StreamWorkerGuard {
    pub(super) worker_id: u64,
    pub(super) active_stream_worker: Arc<AtomicU64>,
    pub(super) stream_active: Arc<AtomicBool>,
    pub(super) router: Arc<StreamRouter>,
    pub(super) cancelled: Arc<AtomicBool>,
}

impl StreamWorkerGuard {
    fn holds_slot(&self) -> bool {
        self.active_stream_worker.load(Ordering::Acquire) == self.worker_id
    }
}

impl Drop for StreamWorkerGuard {
    fn drop(&mut self) {
        self.router.live_done(&self.cancelled);
        if self.holds_slot() {
            self.stream_active.store(false, Ordering::Release);
        }
        // Losing this race just means a newer worker already owns the slot.
        let _ = self.active_stream_worker.compare_exchange(
            self.worker_id,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

/// Queued stream commands split into the audio to apply in order and the
/// Finalize or Cancel that ends the stream, if one is queued. Whatever
/// follows that command is not kept.
pub(super) struct Drained {
    pub(super) feeds: Vec<Vec<f32>>,
    pub(super) end: Option<StreamCmd>,
}

pub(super) fn drain_commands(cmds: impl IntoIterator<Item = StreamCmd>) -> Drained {
    let mut feeds = Vec::new();
    let end = cmds.into_iter().find_map(|cmd| match cmd {
        StreamCmd::Feed(pcm) => {
            feeds.push(pcm);
            None
        }
        terminal => Some(terminal),
    });
    Drained { feeds, end }
}

/// Reads a command channel, discarding audio, until the caller finalizes or
/// cancels. Used when no live decode can run (no model, or one that cannot
/// stream): the finalize handshake still completes and the caller falls back
/// to batch transcription.
pub(super) fn drain_until_finalize(rx: mpsc::Receiver<StreamCmd>) {
    for cmd in rx {
        match cmd {
            StreamCmd::Feed(_) => continue,
            StreamCmd::Finalize { reply, .. } => {
                let _ = reply.send(Ok(None));
                return;
            }
            StreamCmd::Cancel => return,
        }
    }
}
