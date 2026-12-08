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
use crate::settings::{get_settings, write_settings, AppSettings, VadBackend};
use crate::utils;
use anyhow::{anyhow, Result};
use device::{DeviceCache, Preference, Resolution};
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
        let warm_start = matches!(mode, MicrophoneMode::AlwaysOn)
            && !crate::helpers::saver::now(settings.power_saving).saving();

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
        if warm_start {
            manager.start_microphone_stream()?;
        }
        Ok(manager)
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
        resolution
    }

    /// After a successful fallback to the default, make settings and UI say
    /// so. Re-reads first so a microphone the user picked meanwhile survives.
    fn forget_missing_choice(&self, missing: &str) {
        let mut settings = self.settings();
        if settings.selected_microphone.as_deref() != Some(missing) {
            return;
        }
        settings.selected_microphone = None;
        write_settings(&self.core.app, settings);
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
                resolution = self.resolve_device(settings);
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
            if !failed {
                trace!("Microphone stream already active");
                return Ok(());
            }
            warn!("Microphone stream failed; reopening");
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
        let resolution = self.resolve_device(&settings);
        let frames = self.chunk_size()?;
        let (microphone, resolution) = self.open_with_one_retry(&settings, resolution, frames)?;
        *self.core.mic.lock().unwrap() = Some(microphone);
        *open = true;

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
    fn collect(&self, microphone: &OpenMicrophone) -> Vec<f32> {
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
        done.samples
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

    pub fn update_mode(&self, new_mode: MicrophoneMode) -> Result<()> {
        let current = self.core.mode.lock().unwrap().clone();
        match (current, &new_mode) {
            (MicrophoneMode::AlwaysOn, MicrophoneMode::OnDemand) => {
                if self.core.state.lock().unwrap().is_idle() {
                    self.cancel_pending_close();
                    self.stop_microphone_stream();
                }
            }
            (MicrophoneMode::OnDemand, MicrophoneMode::AlwaysOn) => {
                self.cancel_pending_close();
                self.start_microphone_stream()?;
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

        // A recorder can die just before this start, ahead of its failure
        // handler; the start then reports it. Reopen and try once more.
        let mut retried = false;
        loop {
            // On-demand opens here; always-on only checks the stream is still
            // alive and rebuilds it if the device went away.
            if let Err(e) = self.start_microphone_stream() {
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
                return Err(anyhow!(
                    "Failed to reopen microphone with {:?} VAD: {change_error}",
                    backend
                ));
            }
        }
        info!("VAD backend changed to {:?}", backend);
        drop(state);
        Ok(())
    }

    pub fn update_selected_device(&self) -> Result<()> {
        self.invalidate_device_cache();
        let was_open = *self.core.stream_open.lock().unwrap();
        if was_open {
            self.cancel_pending_close();
            self.stop_microphone_stream();
            self.start_microphone_stream()?;
        }
        Ok(())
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

    pub fn stop_recording(&self, binding_id: &str, cancel_generation: u64) -> Option<Vec<f32>> {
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

        let samples = match self.core.mic.lock().unwrap().as_ref() {
            Some(microphone) => self.collect(microphone),
            None => {
                error!("Recorder not available");
                self.core.last_silent.store(false, Ordering::Release);
                Vec::new()
            }
        };
        *self.core.capturing.lock().unwrap() = false;
        {
            let mut state = self.core.state.lock().unwrap();
            self.set_state(&mut state, RecordingState::Idle);
        }
        self.release_microphone_when_idle();

        if self.was_cancelled_since(cancel_generation) {
            debug!("Recording stop cancelled; discarding captured samples");
            return None;
        }
        Some(session::pad_short_clip(samples))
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

    /// Whether the current recording's microphone has delivered anything but
    /// digital silence. True when unknown.
    pub fn heard_sound(&self) -> bool {
        self.heard_now(Heard::sound)
    }

    fn heard_now(&self, read: fn(&Heard) -> bool) -> bool {
        self.core
            .heard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_none_or(|heard| read(heard))
    }

    /// Discards a running recording without returning audio.
    pub fn cancel_recording(&self) {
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
                    let _ = self.collect(microphone);
                }
                *self.core.capturing.lock().unwrap() = false;
                self.release_microphone_when_idle();
            }
        }
    }
}
