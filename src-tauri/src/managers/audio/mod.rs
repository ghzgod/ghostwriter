//! Microphone ownership and the recording lifecycle. The submodules hold the
//! pieces that do not need the app: device choice, detector slot, mute and
//! media ledgers, platform mute, and the recorder wrapper.

mod device;
mod ledger;
mod mic;
mod session;
mod sysmute;
mod vad;

pub use mic::recording_notice_code;
pub use session::{MicrophoneMode, RecordingState};
pub use vad::{create_detector, create_smoothed_detector};

use crate::audio_toolkit::{
    audio::{AudioFrameCallback, LevelCallback},
    CaptureSink, CaptureVad, FeedbackWindow, Heard, VadPolicy,
};
use crate::helpers::clamshell;
use crate::managers::transcription::StreamRouter;
use crate::media_control;
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, update_settings, AppSettings, VadBackend};
use crate::utils;
use anyhow::{anyhow, Result};
use device::{DeviceCache, Preference, Resolution, StreamUse};
use ghostwriter_recorder::{ErrorKind, StartError};
use ledger::{MediaLedger, MuteLedger};
use log::{debug, error, info, trace, warn};
use mic::{MicSpec, OpenMicrophone};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::Emitter;
use vad::Slot;

const IDLE_STREAM_LIFETIME: Duration = Duration::from_secs(30);

/// Handed back by a successful start: resolves once the first audio arrives.
/// Waiting never blocks the shortcut coordinator; callers give it to a worker.
pub struct RecordingReadiness {
    first_audio: mpsc::Receiver<()>,
    ticket: u64,
}

impl RecordingReadiness {
    pub fn wait(self) -> bool {
        self.first_audio.recv().is_ok()
    }

    pub fn generation(&self) -> u64 {
        self.ticket
    }
}

/// What a finished recording yields.
pub struct Recorded {
    pub samples: Vec<f32>,
    /// The microphone or the audio processing failed partway, so this holds
    /// only what was heard before that.
    pub cut_short: bool,
    /// Sound arrived but never speech.
    pub only_noise: bool,
}

/// A microphone choice saved but not yet in use.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DeviceChange {
    /// The saved value to put back if the new one can't be opened.
    previous: Option<String>,
    chosen: Option<String>,
}

impl DeviceChange {
    /// Folds a later choice into one still waiting: the value to go back to is
    /// the one that was last in use.
    fn then(waiting: Option<Self>, next: Self) -> Self {
        match waiting {
            Some(waiting) => Self {
                previous: waiting.previous,
                chosen: next.chosen,
            },
            None => next,
        }
    }

    /// Puts the old value back, unless another one has been picked since.
    fn undo(&self, saved: &mut Option<String>) {
        if *saved == self.chosen {
            saved.clone_from(&self.previous);
        }
    }

    /// Whether `missing`, a microphone that isn't connected, is the one picked:
    /// then there is one to go back to.
    fn picked(&self, missing: &str) -> bool {
        self.previous != self.chosen && self.chosen.as_deref() == Some(missing)
    }
}

/// The microphone the recorder has open.
#[derive(Clone, Debug)]
pub struct CurrentInput {
    pub id: String,
    pub name: String,
    pub id_is_stable: bool,
    pub device_rate_hz: u32,
}

struct Core {
    app: tauri::AppHandle,
    /// Written only through `set_state`, which keeps `live` in step.
    state: Mutex<RecordingState>,
    mode: Mutex<MicrophoneMode>,
    mic: Mutex<Option<OpenMicrophone>>,
    vad: Mutex<Slot<CaptureVad>>,
    /// Zero-based input channel, or `None` to mix all. Held here because the
    /// setting is persisted only after a channel change reopens successfully.
    channel: Mutex<Option<u16>>,
    /// Keep a Bluetooth headset on this Mac while recording; held here for the
    /// same reason as `channel`.
    airpods: AtomicBool,
    on_levels: LevelCallback,
    on_audio: AudioFrameCallback,
    stream_open: Mutex<bool>,
    /// A microphone picked during a recording, applied once it has ended.
    device_change: Mutex<Option<DeviceChange>>,
    /// A microphone picked while the stream was closed. The next open tries it,
    /// and goes back to the one before when it can't be opened.
    untried: Mutex<Option<DeviceChange>>,
    /// The last open asked for the microphone reserved for a closed lid, so it
    /// says nothing about the regular choice.
    lid_used: AtomicBool,
    /// The microphone the open stream was asked for.
    stream_use: Mutex<StreamUse>,
    capturing: Mutex<bool>,
    mute: Mutex<MuteLedger>,
    media: Mutex<MediaLedger>,
    close_ticket: AtomicU64,
    cancel_ticket: AtomicU64,
    /// Lock-free mirror of "state is Recording or Stopping". UI polls read
    /// this instead of `state`, which a worker may hold across a slow open.
    live: AtomicBool,
    /// Bumped when a recording starts, stops or is cancelled, so first-sample
    /// UI and chime work for an ended session is recognised as stale.
    capture_ticket: AtomicU64,
    devices: DeviceCache,
    last_silent: AtomicBool,
    feedback: FeedbackWindow,
    /// What the current recording has heard, fresh per start. `None` before
    /// the first recording or after a failed start.
    heard: Mutex<Option<Arc<Heard>>>,
}

#[derive(Clone)]
pub struct AudioRecordingManager {
    core: Arc<Core>,
}

impl AudioRecordingManager {
    pub fn new(app: &tauri::AppHandle, stream_router: Arc<StreamRouter>) -> Result<Self> {
        let settings = get_settings(app);
        let mode = if settings.always_on_microphone {
            MicrophoneMode::AlwaysOn
        } else {
            MicrophoneMode::OnDemand
        };
        let levels_app = app.clone();
        let on_levels: LevelCallback =
            Arc::new(move |levels| utils::emit_levels(&levels_app, &levels));
        let on_audio: AudioFrameCallback = Arc::new(move |frame| stream_router.feed(frame));
        let manager = Self {
            core: Arc::new(Core {
                app: app.clone(),
                state: Mutex::new(RecordingState::Idle),
                mode: Mutex::new(mode),
                mic: Mutex::new(None),
                vad: Mutex::new(Slot::Unloaded),
                channel: Mutex::new(settings.selected_channel),
                airpods: AtomicBool::new(settings.airpods_mode),
                on_levels,
                on_audio,
                stream_open: Mutex::new(false),
                device_change: Mutex::new(None),
                untried: Mutex::new(None),
                lid_used: AtomicBool::new(false),
                stream_use: Mutex::default(),
                capturing: Mutex::new(false),
                mute: Mutex::new(MuteLedger::default()),
                media: Mutex::new(MediaLedger::default()),
                close_ticket: AtomicU64::new(0),
                cancel_ticket: AtomicU64::new(0),
                live: AtomicBool::new(false),
                capture_ticket: AtomicU64::new(0),
                devices: DeviceCache::default(),
                last_silent: AtomicBool::new(false),
                feedback: FeedbackWindow::new(),
                heard: Mutex::new(None),
            }),
        };
        Ok(manager)
    }

    /// Opens the always-on stream at startup. A failure leaves the manager idle
    /// and the next recording tries again, so the app still starts.
    pub fn warm_start(&self) -> Result<()> {
        let always_on = matches!(*self.core.mode.lock().unwrap(), MicrophoneMode::AlwaysOn);
        if always_on && !self.saves_power() {
            self.start_microphone_stream()?;
        }
        Ok(())
    }

    fn settings(&self) -> AppSettings {
        get_settings(&self.core.app)
    }

    fn set_state(&self, slot: &mut RecordingState, next: RecordingState) {
        self.core.live.store(next.is_live(), Ordering::SeqCst);
        *slot = next;
    }

    fn cancel_pending_close(&self) {
        self.core.close_ticket.fetch_add(1, Ordering::SeqCst);
    }

    /* ---------- device choice -------------------------------------------- */

    pub fn invalidate_device_cache(&self) {
        self.core.devices.forget();
    }

    fn resolve_device(&self, settings: &AppSettings) -> Resolution {
        let probe = || {
            let began = Instant::now();
            let closed = clamshell::is_clamshell().unwrap_or(false);
            debug!(
                "device resolve: clamshell_check={:?} (clamshell={})",
                began.elapsed(),
                closed
            );
            closed
        };
        let preference = Preference::from_settings(
            settings.clamshell_microphone.as_deref(),
            settings.selected_microphone.as_deref(),
            probe,
        );
        let lid_used = matches!(preference, Preference::LidClosed(_));
        self.core.lid_used.store(lid_used, Ordering::Release);
        let mut stream_use = StreamUse::new(&preference);
        let began = Instant::now();
        let resolution = device::resolve(preference, &self.core.devices, || {
            ghostwriter_recorder::list_input_devices()
                .map(|all| all.into_iter().map(|d| (d.name, d.id)).collect::<Vec<_>>())
        });
        debug!(
            "device resolve: enumerate={:?} (found={})",
            began.elapsed(),
            resolution.device.is_some()
        );
        stream_use.resolved(&resolution);
        *self.core.stream_use.lock().unwrap() = stream_use;
        resolution
    }

    /// Whether the lid, or the microphone picked for a closed one, asks for
    /// another device than the open stream was opened for, or the one it was
    /// opened for couldn't be found then and is there now.
    fn wants_another_device(&self) -> bool {
        let settings = self.settings();
        let now = Preference::from_settings(
            settings.clamshell_microphone.as_deref(),
            settings.selected_microphone.as_deref(),
            || clamshell::is_clamshell().unwrap_or(false),
        );
        self.core.stream_use.lock().unwrap().outdated(&now, |name| {
            ghostwriter_recorder::list_input_devices()
                .is_ok_and(|all| all.iter().any(|device| device.name == name))
        })
    }

    /// [`Self::resolve_device`], refusing the system default for a microphone
    /// that was just picked and can't be found: the one before it is better.
    fn resolve_wanted(&self, settings: &AppSettings) -> Result<Resolution> {
        let resolution = self.resolve_device(settings);
        let untried = self.core.untried.lock().unwrap();
        let picked = |name: &str| untried.as_ref().is_some_and(|change| change.picked(name));
        match (&resolution.missing_choice, &resolution.unlisted_choice) {
            (Some(missing), _) if picked(missing) => {
                Err(anyhow!("The microphone '{missing}' is not connected"))
            }
            (_, Some(unlisted)) if picked(unlisted) => Err(anyhow!(
                "The microphones could not be listed to find '{unlisted}'"
            )),
            _ => Ok(resolution),
        }
    }

    /// After a successful fallback to the default, make settings and UI say
    /// so. Re-reads first so a microphone the user picked meanwhile survives.
    fn forget_missing_choice(&self, missing: &str) {
        let forgotten = update_settings(&self.core.app, |settings| {
            let still_chosen = settings.selected_microphone.as_deref() == Some(missing);
            if still_chosen {
                settings.selected_microphone = None;
            }
            still_chosen
        });
        if !forgotten {
            return;
        }
        let _ = self.core.app.emit(
            "settings-changed",
            serde_json::json!({ "setting": "selected_microphone", "value": "Default" }),
        );
    }

    /* ---------- detector ---------------------------------------------------- */

    fn load_detector(&self) -> Result<CaptureVad> {
        vad::create_capture_vad(self.settings().vad_backend, &self.core.app)
    }

    pub fn preload_vad(&self) -> Result<()> {
        self.core
            .vad
            .lock()
            .unwrap()
            .ensure(|| self.load_detector())
    }

    fn chunk_size(&self) -> Result<usize> {
        self.preload_vad()?;
        let size = self.core.vad.lock().unwrap().frame_samples();
        size.ok_or_else(|| anyhow!("VAD is not available"))
    }

    /* ---------- mute and media -------------------------------------------- */

    /// Mutes output when the setting is on and the stream is open, unless this
    /// recording (`generation`) has already ended.
    pub fn apply_mute(&self, generation: u64) {
        if !self.settings().mute_while_recording {
            return;
        }
        // Lock order: stream_open before mute (as in stop_microphone_stream).
        let open = self.core.stream_open.lock().unwrap();
        let mut ledger = self.core.mute.lock().unwrap();
        if ledger.is_engaged() || !self.is_recording_readiness_current(generation) || !*open {
            return;
        }
        ledger.engage(sysmute::get, sysmute::set);
        debug!("Mute applied (prev_muted={:?})", ledger.before());
    }

    pub fn remove_mute(&self) {
        let mut ledger = self.core.mute.lock().unwrap();
        let before = ledger.before();
        if ledger.release(sysmute::restore) {
            debug!("Mute removed (restored prev_muted={:?})", before);
        }
    }

    fn release_mute_quietly(&self) {
        self.core.mute.lock().unwrap().release(sysmute::restore);
    }

    /// Pauses playing media on its own thread so neither recording nor the
    /// start sound waits for it. If the recording ends first, the thread
    /// resumes what it paused.
    pub fn pause_media(&self, generation: u64) {
        if !self.settings().pause_media_while_recording {
            return;
        }
        let ticket = {
            let mut ledger = self.core.media.lock().unwrap();
            if ledger.is_open() || !self.is_recording_readiness_current(generation) {
                return;
            }
            ledger.begin()
        };
        let Some(ticket) = ticket else {
            return;
        };
        let core = Arc::clone(&self.core);
        thread::spawn(move || {
            if !media_control::pause_if_playing() {
                return;
            }
            let live = core.media.lock().unwrap().confirm(ticket);
            if !live {
                debug!("Recording ended before media paused; resuming");
                media_control::resume();
            }
        });
    }

    /// Resumes media we paused, even if the setting was turned off meanwhile.
    /// Safe on every end path: it does nothing unless we paused.
    pub fn resume_media(&self) {
        if self.core.media.lock().unwrap().close() {
            thread::spawn(media_control::resume);
        }
    }

    /// As `resume_media` but finished before returning, for app exit.
    pub fn resume_media_blocking(&self) {
        if self.core.media.lock().unwrap().close() {
            media_control::resume();
        }
    }

    /* ---------- stream lifecycle ------------------------------------------ */

    fn open_with_one_retry(
        &self,
        settings: &AppSettings,
        mut resolution: Resolution,
        frames: usize,
    ) -> Result<(OpenMicrophone, Resolution)> {
        let channel = *self.core.channel.lock().unwrap();
        let take_headset = self.core.airpods.load(Ordering::Acquire);
        let spec_for = |r: &Resolution| MicSpec {
            device: r.device.clone(),
            channel,
            take_headset,
            chunk_frames: frames,
        };

        match mic::open_on_channel(&spec_for(&resolution)) {
            Ok(microphone) => Ok((microphone, resolution)),
            Err(first) if resolution.from_cache => {
                warn!("Recorder open failed ({first}); re-resolving device and retrying once");
                self.invalidate_device_cache();
                resolution = self.resolve_wanted(settings)?;
                let microphone = mic::open_on_channel(&spec_for(&resolution))?;
                Ok((microphone, resolution))
            }
            Err(first) => Err(first.into()),
        }
    }

    pub fn start_microphone_stream(&self) -> Result<()> {
        let mut open = self.core.stream_open.lock().unwrap();
        if *open {
            // `stream_open` records that we opened a stream, not that it is
            // still healthy; rebuild a failed recorder before it is handed out.
            let failed = self
                .core
                .mic
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(OpenMicrophone::needs_reopen);
            // A recording on a failed stream keeps what it has; reopening now
            // would throw it away.
            if *self.core.capturing.lock().unwrap() || !(failed || self.wants_another_device()) {
                trace!("Microphone stream already active");
                return Ok(());
            }
            if failed {
                warn!("Microphone stream failed; reopening");
            } else {
                info!("Another microphone is asked for; reopening the stream");
            }
            // Inline teardown: stop_microphone_stream would re-take `stream_open`.
            self.release_mute_quietly();
            let dead = self.core.mic.lock().unwrap().take();
            if let Some(dead) = dead {
                self.close_microphone(dead);
            }
            *open = false;
            self.invalidate_device_cache();
        }

        let began = Instant::now();
        // The caller mutes after the start sound; a mute left over from a
        // previous stream is undone, never just forgotten.
        self.release_mute_quietly();

        let settings = self.settings();
        let resolution = self.resolve_wanted(&settings)?;
        let frames = self.chunk_size()?;
        let (microphone, resolution) = self.open_with_one_retry(&settings, resolution, frames)?;
        *self.core.mic.lock().unwrap() = Some(microphone);
        *open = true;
        if !self.core.lid_used.load(Ordering::Acquire) {
            // The saved choice works, so it is the one to go back to from now on.
            *self.core.untried.lock().unwrap() = None;
        }

        if let Some(missing) = &resolution.missing_choice {
            // Only now: a failed fallback must not erase the preference.
            self.forget_missing_choice(missing);
        }
        info!("Microphone stream initialized in {:?}", began.elapsed());
        Ok(())
    }

    pub fn stop_microphone_stream(&self) {
        let mut open = self.core.stream_open.lock().unwrap();
        if !*open {
            return;
        }
        self.release_mute_quietly();
        let taken = self.core.mic.lock().unwrap().take();
        if let Some(microphone) = taken {
            self.close_microphone(microphone);
        }
        *open = false;
        debug!("Microphone stream stopped");
    }

    /// Closes a microphone, first discarding any recording on it.
    fn close_microphone(&self, microphone: OpenMicrophone) {
        let mut capturing = self.core.capturing.lock().unwrap();
        if std::mem::take(&mut *capturing) {
            let _ = self.collect(&microphone);
        }
        if let Err(e) = microphone.recorder.close() {
            warn!("Closing the microphone failed: {e}");
        }
    }

    /// Stops the recording on `microphone`, takes back its detector and
    /// returns the audio.
    fn collect(&self, microphone: &OpenMicrophone) -> (Vec<f32>, bool) {
        let done = mic::finish(microphone);
        {
            let mut slot = self.core.vad.lock().unwrap();
            match done.vad {
                Some(detector) => slot.give_back(detector),
                None => slot.forget(),
            }
        }
        self.core
            .last_silent
            .store(done.input_silent, Ordering::Release);
        (done.samples, done.cut_short)
    }

    /// After a recording: on-demand mode closes the stream (lazily if so
    /// configured), and so does always-on mode when power saving asks, since
    /// an open stream costs energy while idle.
    fn release_microphone_when_idle(&self) {
        let settings = self.settings();
        let on_demand = matches!(*self.core.mode.lock().unwrap(), MicrophoneMode::OnDemand);
        let saving = crate::helpers::saver::now(settings.power_saving).saving();
        if !(on_demand || saving) {
            return;
        }
        if settings.lazy_stream_close {
            self.schedule_lazy_close();
        } else {
            self.stop_microphone_stream();
        }
    }

    fn schedule_lazy_close(&self) {
        let ticket = self.core.close_ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(IDLE_STREAM_LIFETIME);
            // Holding `state` across check and close serializes against
            // try_start_recording; stop_microphone_stream never takes it.
            let state = me.core.state.lock().unwrap();
            if me.core.close_ticket.load(Ordering::SeqCst) == ticket && state.is_idle() {
                info!(
                    "Closing idle microphone stream after {:?}",
                    IDLE_STREAM_LIFETIME
                );
                me.stop_microphone_stream();
            }
        });
    }

    fn saves_power(&self) -> bool {
        crate::helpers::saver::now(self.settings().power_saving).saving()
    }

    /// Power Saving was changed: closes the stream that always-on mode keeps
    /// open while idle, or opens it again. Opening a device takes a while, so
    /// it happens off the caller's thread.
    pub fn power_saving_changed(&self) {
        let me = self.clone();
        thread::spawn(move || {
            // Held across it, so a recording can't start into it. One going on
            // settles it when it ends.
            let state = me.core.state.lock().unwrap();
            let always_on = matches!(*me.core.mode.lock().unwrap(), MicrophoneMode::AlwaysOn);
            if !always_on || !state.is_idle() {
                return;
            }
            if !me.saves_power() {
                me.cancel_pending_close();
                if let Err(e) = me.open_or_go_back() {
                    warn!("Failed to open the microphone after power saving ended: {e}");
                }
            } else if *me.core.stream_open.lock().unwrap() {
                me.release_microphone_when_idle();
            }
        });
    }

    pub fn update_mode(&self, new_mode: MicrophoneMode) -> Result<()> {
        let current = self.core.mode.lock().unwrap().clone();
        match (current, &new_mode) {
            (MicrophoneMode::AlwaysOn, MicrophoneMode::OnDemand) => {
                // Held across the close, so a recording can't start into it.
                let state = self.core.state.lock().unwrap();
                if state.is_idle() {
                    self.cancel_pending_close();
                    self.stop_microphone_stream();
                }
            }
            (MicrophoneMode::OnDemand, MicrophoneMode::AlwaysOn) => {
                let _state = self.core.state.lock().unwrap();
                // As at launch, power saving opens it only to record.
                if !self.saves_power() {
                    self.cancel_pending_close();
                    self.open_or_go_back()?;
                }
            }
            _ => {}
        }
        *self.core.mode.lock().unwrap() = new_mode;
        Ok(())
    }

    /* ---------- recording -------------------------------------------------- */

    pub fn feedback_window(&self) -> FeedbackWindow {
        self.core.feedback.clone()
    }

    /// One try at starting on the open microphone. The caller holds `state`.
    fn start_once(
        &self,
        binding_id: &str,
        policy: VadPolicy,
        state: &mut RecordingState,
        retried: bool,
    ) -> Result<Option<RecordingReadiness>> {
        let (ready_tx, receiver) = mpsc::channel();
        let heard = Arc::new(Heard::default());
        let sink = CaptureSink::new(
            self.core
                .vad
                .lock()
                .unwrap()
                .lend(|| self.load_detector())?,
            policy,
            Arc::clone(&self.core.on_levels),
            Arc::clone(&self.core.on_audio),
            ready_tx,
        )
        .with_feedback_window(self.core.feedback.clone())
        .with_heard(Arc::clone(&heard));
        *self.core.heard.lock().unwrap() = Some(heard);

        let guard = self.core.mic.lock().unwrap();
        let Some(microphone) = guard.as_ref() else {
            self.core.vad.lock().unwrap().give_back(sink.into_vad());
            *self.core.heard.lock().unwrap() = None;
            return Err(anyhow!("Recorder not available"));
        };
        match microphone.recorder.start(sink) {
            Ok(()) => {
                let generation = self.core.capture_ticket.fetch_add(1, Ordering::AcqRel) + 1;
                *self.core.capturing.lock().unwrap() = true;
                self.set_state(
                    state,
                    RecordingState::Recording {
                        binding_id: binding_id.to_string(),
                    },
                );
                debug!("Recording requested for binding {binding_id}");
                Ok(Some(RecordingReadiness {
                    first_audio: receiver,
                    ticket: generation,
                }))
            }
            Err(StartError { error, sink }) => {
                self.core.vad.lock().unwrap().give_back(sink.into_vad());
                *self.core.heard.lock().unwrap() = None;
                if retried || error.kind() == ErrorKind::AlreadyRecording {
                    return Err(anyhow::Error::new(error).context("Failed to start recorder"));
                }
                warn!("Microphone failed before this recording ({error}); reopening");
                microphone.condemn();
                Ok(None)
            }
        }
    }

    pub fn try_start_recording(
        &self,
        binding_id: &str,
        vad_policy: VadPolicy,
    ) -> Result<RecordingReadiness> {
        let mut state = self.core.state.lock().unwrap();
        if !state.is_idle() {
            return Err(anyhow!("Already recording"));
        }
        self.cancel_pending_close();
        self.apply_device_change();

        // A recorder can die just before this start, ahead of its failure
        // handler; the start then reports it. Reopen and try once more.
        let mut retried = false;
        loop {
            // On-demand opens here; always-on only checks the stream is still
            // alive and rebuilds it if the device went away.
            if let Err(e) = self.open_or_go_back() {
                error!("Failed to open microphone stream: {e}");
                return Err(e);
            }
            if let Some(ready) = self.start_once(binding_id, vad_policy, &mut state, retried)? {
                return Ok(ready);
            }
            retried = true;
        }
    }

    /// Swaps the detector while idle. A warm stream is reopened with the new
    /// detector's chunk size first; if that fails the old detector comes back
    /// so the persisted setting can stay as it was.
    pub fn update_vad_backend(&self, backend: VadBackend) -> Result<()> {
        let state = self.core.state.lock().unwrap();
        if !state.is_idle() {
            return Err(anyhow!("Cannot change the VAD backend while recording"));
        }
        let replacement = vad::create_capture_vad(backend, &self.core.app)?;
        let was_open = *self.core.stream_open.lock().unwrap();

        self.cancel_pending_close();
        if was_open {
            self.stop_microphone_stream();
        }
        let previous = self.core.vad.lock().unwrap().swap_in(replacement);
        if was_open {
            if let Err(change_error) = self.start_microphone_stream() {
                *self.core.vad.lock().unwrap() = previous;
                if let Err(rollback_error) = self.start_microphone_stream() {
                    error!(
                        "Failed to restore microphone stream after VAD backend change failed: {rollback_error}"
                    );
                }
                self.release_microphone_when_idle();
                return Err(anyhow!(
                    "Failed to reopen microphone with {:?} VAD: {change_error}",
                    backend
                ));
            }
            self.release_microphone_when_idle();
        }
        info!("VAD backend changed to {:?}", backend);
        drop(state);
        Ok(())
    }

    /// Switches to the microphone just saved. During a recording the switch
    /// waits for its end. When the new one can't be opened, `previous` is saved
    /// again and reopened, and a notice says so. Returns whether the new one is
    /// in use or still to be tried.
    pub fn change_microphone(&self, previous: Option<String>) -> bool {
        let change = DeviceChange {
            previous,
            chosen: self.settings().selected_microphone,
        };
        let state = self.core.state.lock().unwrap();
        let mut waiting = self.core.device_change.lock().unwrap();
        let change = DeviceChange::then(waiting.take(), change);
        if !state.is_idle() {
            *waiting = Some(change);
            return true;
        }
        drop(waiting);
        let switched = self.reopen_on(&change);
        if let Err(e) = &switched {
            self.report_failed_switch(e);
        }
        // Reopening cancelled the close that was waiting.
        self.release_microphone_when_idle();
        switched.is_ok()
    }

    /// The caller holds `state`, idle.
    fn reopen_on(&self, change: &DeviceChange) -> Result<()> {
        // Another one was picked: what the last switch said is over.
        notices::clear_matching(
            &self.core.app,
            NoticeSource::Microphone,
            Some(NoticeCode::MicrophoneNotSwitched),
        );
        self.invalidate_device_cache();
        {
            let mut untried = self.core.untried.lock().unwrap();
            *untried = Some(DeviceChange::then(untried.take(), change.clone()));
        }
        if !*self.core.stream_open.lock().unwrap() {
            return Ok(());
        }
        self.cancel_pending_close();
        self.stop_microphone_stream();
        let Err(error) = self.start_microphone_stream() else {
            return Ok(());
        };
        if self.core.lid_used.load(Ordering::Acquire) {
            // The choice itself wasn't tried; the next recording reports this.
            warn!("Failed to reopen the microphone for a closed lid: {error}");
            return Ok(());
        }
        let untried = self.core.untried.lock().unwrap().take();
        self.go_back(untried.as_ref().unwrap_or(change));
        if let Err(again) = self.start_microphone_stream() {
            error!("Failed to reopen the previous microphone: {again}");
        }
        Err(error)
    }

    /// Saves the microphone `change` replaced again, and shows it.
    fn go_back(&self, change: &DeviceChange) {
        update_settings(&self.core.app, |settings| {
            change.undo(&mut settings.selected_microphone)
        });
        self.invalidate_device_cache();
        let _ = self.core.app.emit(
            "settings-changed",
            serde_json::json!({ "setting": "selected_microphone" }),
        );
    }

    /// Opens the stream. When a microphone picked since it was last open can't
    /// be opened, the one before it is saved again and used, with a notice. The
    /// caller holds `state`.
    fn open_or_go_back(&self) -> Result<()> {
        let Err(error) = self.start_microphone_stream() else {
            return Ok(());
        };
        if self.core.lid_used.load(Ordering::Acquire) {
            return Err(error);
        }
        let untried = self.core.untried.lock().unwrap().take();
        let Some(change) = untried.filter(|change| change.previous != change.chosen) else {
            return Err(error);
        };
        self.go_back(&change);
        self.start_microphone_stream()?;
        self.report_failed_switch(&error);
        Ok(())
    }

    /// Tells which microphone is in use when the one before it opened, else why
    /// none is.
    fn report_failed_switch(&self, error: &anyhow::Error) {
        error!("Failed to switch microphones: {error}");
        let notice = match self.current_input_device() {
            Some(in_use) => {
                Notice::new(NoticeCode::MicrophoneNotSwitched, NoticeSource::Microphone)
                    .with_detail(in_use.name)
            }
            None => Notice::new(recording_notice_code(error), NoticeSource::Dictation),
        };
        notices::raise_without_overlay(&self.core.app, notice);
    }

    /// Applies a choice that waited for a recording to end. The caller holds
    /// `state`, idle.
    fn apply_device_change(&self) {
        let Some(change) = self.core.device_change.lock().unwrap().take() else {
            return;
        };
        let Err(e) = self.reopen_on(&change) else {
            return;
        };
        self.report_failed_switch(&e);
    }

    /// [`Self::apply_device_change`] off the caller's thread, so opening a
    /// device never delays the transcription.
    fn apply_device_change_soon(&self) {
        if self.core.device_change.lock().unwrap().is_none() {
            return;
        }
        let me = self.clone();
        thread::spawn(move || {
            let state = me.core.state.lock().unwrap();
            if !state.is_idle() {
                return;
            }
            me.apply_device_change();
            me.release_microphone_when_idle();
        });
    }

    /// Runs `change` on a stopped stream and reopens it after, undoing the
    /// change if the reopen fails. Serialized against recording start/stop.
    fn with_stream_restarted(
        &self,
        refuse: &str,
        change: impl FnOnce() -> Box<dyn FnOnce()>,
    ) -> Result<()> {
        let state = self.core.state.lock().unwrap();
        if !state.is_idle() {
            return Err(anyhow!("{refuse}"));
        }
        let was_open = *self.core.stream_open.lock().unwrap();
        if was_open {
            self.cancel_pending_close();
            self.stop_microphone_stream();
        }
        let undo = change();
        if was_open {
            if let Err(error) = self.start_microphone_stream() {
                undo();
                return Err(error);
            }
            self.release_microphone_when_idle();
        }
        drop(state);
        Ok(())
    }

    pub fn update_selected_channel(&self, selected_channel: Option<u16>) -> Result<()> {
        let me = self.clone();
        self.with_stream_restarted(
            "Cannot change the input channel while recording",
            move || {
                let before =
                    std::mem::replace(&mut *me.core.channel.lock().unwrap(), selected_channel);
                Box::new(move || *me.core.channel.lock().unwrap() = before)
            },
        )
    }

    /// Takes effect on the next open, so a warm stream is reopened.
    pub fn update_airpods_mode(&self, enabled: bool) -> Result<()> {
        let me = self.clone();
        self.with_stream_restarted("Cannot change AirPods mode while recording", move || {
            let before = me.core.airpods.swap(enabled, Ordering::AcqRel);
            Box::new(move || me.core.airpods.store(before, Ordering::Release))
        })
    }

    pub fn invalidate_recording_readiness(&self) {
        self.core.capture_ticket.fetch_add(1, Ordering::AcqRel);
    }

    pub fn is_recording_readiness_current(&self, generation: u64) -> bool {
        self.core.capture_ticket.load(Ordering::Acquire) == generation
    }

    pub fn cancel_generation(&self) -> u64 {
        self.core.cancel_ticket.load(Ordering::Acquire)
    }

    pub fn was_cancelled_since(&self, generation: u64) -> bool {
        self.core.cancel_ticket.load(Ordering::Acquire) != generation
    }

    /// The open recorder's device: id, name, whether the id survives a
    /// replug, and the rate the device itself runs at.
    pub fn current_input_device(&self) -> Option<CurrentInput> {
        let guard = self.core.mic.lock().unwrap_or_else(|e| e.into_inner());
        let info = guard.as_ref()?.recorder.info();
        Some(CurrentInput {
            id: info.device.id.clone(),
            name: info.device.name.clone(),
            id_is_stable: info.device.id_is_stable,
            device_rate_hz: info.device_format.sample_rate,
        })
    }

    /// Whether the last stopped recording's device sent only digital silence.
    pub fn last_input_silent(&self) -> bool {
        self.core.last_silent.load(Ordering::Acquire)
    }

    pub fn stop_recording(&self, binding_id: &str, cancel_generation: u64) -> Option<Recorded> {
        self.invalidate_recording_readiness();
        let mut state = self.core.state.lock().unwrap();
        if !state.owned_by(binding_id) {
            return None;
        }
        self.set_state(&mut state, RecordingState::Stopping);
        drop(state);

        // Only the user's explicit setting extends the capture; streaming
        // VAD adds no hidden post-release time.
        let extra_ms = self.settings().extra_recording_buffer_ms;
        if extra_ms > 0 {
            debug!(
                "Extra recording buffer: sleeping {}ms before stopping",
                extra_ms
            );
            let cut_short = session::linger(Duration::from_millis(extra_ms), || {
                self.was_cancelled_since(cancel_generation)
            });
            if cut_short {
                debug!("Recording stop cancelled during extra buffer");
            }
        }

        let (samples, cut_short) = match self.core.mic.lock().unwrap().as_ref() {
            Some(microphone) => self.collect(microphone),
            None => {
                error!("Recorder not available");
                self.core.last_silent.store(false, Ordering::Release);
                (Vec::new(), true)
            }
        };
        // Read now that the buffer and the detector's last frames are in, and
        // before another recording can replace it.
        let only_noise = self.heard_now(Heard::sound) && !self.heard_speech();
        *self.core.capturing.lock().unwrap() = false;
        {
            let mut state = self.core.state.lock().unwrap();
            self.set_state(&mut state, RecordingState::Idle);
        }
        self.release_microphone_when_idle();
        self.apply_device_change_soon();

        if self.was_cancelled_since(cancel_generation) {
            debug!("Recording stop cancelled; discarding captured samples");
            return None;
        }
        Some(Recorded {
            samples: session::pad_short_clip(samples),
            cut_short,
            only_noise,
        })
    }

    /// Lock-free: polled from the webview thread, which must never wait on
    /// a worker that holds `state` across a slow device open.
    pub fn is_recording(&self) -> bool {
        self.core.live.load(Ordering::SeqCst)
    }

    /// Whether the current recording has contained speech yet. True when
    /// unknown, so an unknown state never discards real speech.
    pub fn heard_speech(&self) -> bool {
        self.heard_now(Heard::speech)
    }

    fn heard_now(&self, read: fn(&Heard) -> bool) -> bool {
        self.core
            .heard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_none_or(|heard| read(heard))
    }

    /// Discards a running recording without returning audio. `true` when the
    /// recording had failed or lost sound by then.
    pub fn cancel_recording(&self) -> bool {
        let mut cut_short = false;
        self.invalidate_recording_readiness();
        self.core.cancel_ticket.fetch_add(1, Ordering::AcqRel);
        let mut state = self.core.state.lock().unwrap();
        match &*state {
            RecordingState::Idle => {}
            RecordingState::Stopping => {
                debug!("Cancellation requested while recording is stopping");
            }
            RecordingState::Recording { .. } => {
                self.set_state(&mut state, RecordingState::Idle);
                drop(state);

                // A cancelled recording never reaches the stop path, and a
                // warm stream keeps running, so audio is restored here.
                self.remove_mute();
                self.resume_media();
                if let Some(microphone) = self.core.mic.lock().unwrap().as_ref() {
                    cut_short = self.collect(microphone).1;
                }
                *self.core.capturing.lock().unwrap() = false;
                self.release_microphone_when_idle();
                self.apply_device_change_soon();
            }
        }
        cut_short
    }
}

#[cfg(test)]
mod tests {
    use super::DeviceChange;

    fn change(previous: &str, chosen: &str) -> DeviceChange {
        DeviceChange {
            previous: Some(previous.into()),
            chosen: Some(chosen.into()),
        }
    }

    #[test]
    fn a_second_choice_while_waiting_keeps_the_microphone_in_use_to_go_back_to() {
        let waiting = DeviceChange::then(None, change("desk", "headset"));
        let merged = DeviceChange::then(Some(waiting), change("headset", "webcam"));
        assert_eq!(merged, change("desk", "webcam"));
    }

    #[test]
    fn a_failed_switch_puts_the_saved_value_back_unless_it_moved_on() {
        let mut saved = Some("headset".to_string());
        change("desk", "headset").undo(&mut saved);
        assert_eq!(saved.as_deref(), Some("desk"));
        let mut saved = Some("webcam".to_string());
        change("desk", "headset").undo(&mut saved);
        assert_eq!(saved.as_deref(), Some("webcam"));
    }

    #[test]
    fn only_a_picked_microphone_that_is_missing_goes_back() {
        assert!(change("desk", "headset").picked("headset"));
        assert!(!change("desk", "headset").picked("webcam"));
        // Picked again: there is nothing else to go back to.
        assert!(!change("headset", "headset").picked("headset"));
        let from_default = DeviceChange {
            previous: None,
            chosen: Some("headset".into()),
        };
        assert!(from_default.picked("headset"));
    }
}
