//! Messages the transcription side pushes to the frontend: model lifecycle
//! changes and the live overlay's text and phase.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Emitter};
use tauri_specta::Event;

/// Name of the channel every model lifecycle change goes out on.
const MODEL_STATE_CHANNEL: &str = "model-state-changed";

/// Lifecycle notice for the model, sent on `model-state-changed`.
#[derive(Debug, Clone, Serialize)]
pub struct ModelStateEvent {
    pub model_id: Option<String>,
    pub model_name: Option<String>,
    pub error: Option<String>,
    pub event_type: String,
}

impl ModelStateEvent {
    fn of_kind(kind: &str) -> Self {
        ModelStateEvent {
            model_id: None,
            model_name: None,
            error: None,
            event_type: kind.to_owned(),
        }
    }

    /// A load of `model_id` has begun.
    pub(super) fn loading_started(model_id: &str) -> Self {
        Self::of_kind("loading_started").about(model_id, None)
    }

    /// The load of `model_id` ended without a usable model. `name` is absent
    /// while the registry has not been consulted yet.
    pub(super) fn loading_failed(model_id: &str, name: Option<&str>, error: &str) -> Self {
        Self::of_kind("loading_failed")
            .about(model_id, name)
            .failing_with(error)
    }

    pub(super) fn loading_completed(model_id: &str, name: &str) -> Self {
        Self::of_kind("loading_completed").about(model_id, Some(name))
    }

    /// No model is loaded; `error` says why when the engine dropped it.
    pub(super) fn unloaded(error: Option<&str>) -> Self {
        let event = Self::of_kind("unloaded");
        match error {
            Some(reason) => event.failing_with(reason),
            None => event,
        }
    }

    fn about(mut self, model_id: &str, name: Option<&str>) -> Self {
        self.model_id = Some(model_id.to_owned());
        self.model_name = name.map(str::to_owned);
        self
    }

    fn failing_with(mut self, error: &str) -> Self {
        self.error = Some(error.to_owned());
        self
    }

    /// Delivery is best effort: a window that is gone has nothing to update.
    pub(super) fn send(self, app: &AppHandle) {
        let _ = app.emit(MODEL_STATE_CHANNEL, self);
    }
}

/// A frame of live text for the overlay while a stream runs. The
/// `committed` prefix only ever grows; the `tentative` tail can still change.
#[derive(Type, Debug, Clone, Deserialize, Serialize, tauri_specta::Event)]
pub struct StreamTextEvent {
    /// The dictation the text belongs to.
    pub session: u64,
    pub committed: String,
    pub tentative: String,
}

/// Which face the streaming overlay card should show.
#[derive(Eq, PartialEq, Debug, Clone, Copy, Type, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamPhase {
    /// Taking audio and showing live text, or waiting for the stream to open.
    /// The frontend begins here, so Rust never sends it; it only sends the
    /// moves out of it.
    #[serde(rename = "listening")]
    Listening,
    /// Wrapping up or post-processing; the card shows a spinner.
    Working,
}

/// What the spinner is for, so the frontend can pick the right label.
#[derive(Eq, PartialEq, Debug, Clone, Copy, Type, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamWorkKind {
    Transcribing,
    Polishing,
}

/// Flips the streaming overlay into its spinner state.
#[derive(Type, Debug, Clone, Deserialize, Serialize, tauri_specta::Event)]
pub struct StreamPhaseEvent {
    pub phase: StreamPhase,
    /// Set only while `phase` is `Working`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<StreamWorkKind>,
}

/// Puts both halves of the text on the overlay and reports the same text to
/// the ask-when-unsure tracker.
///
/// `session` is the dictation the words came from: a decode that ends after its
/// dictation was cancelled has nothing to show in the next one.
pub(super) fn emit_stream_text(handle: &AppHandle, session: u64, settled: &str, provisional: &str) {
    let current = move || crate::utils::owns_session(session);
    if !current() {
        return;
    }
    crate::unsure::note_preview(settled, provisional, current);
    let frame = StreamTextEvent {
        session,
        committed: settled.to_owned(),
        tentative: provisional.to_owned(),
    };
    let app = handle.clone();
    in_show_order(handle, move || {
        if current() {
            send_frame(&frame, |frame| {
                let _ = frame.emit(&app);
            });
        }
    });
}

/// Keeps `frame` for an overlay page that isn't listening yet, then sends it.
pub(crate) fn send_frame(frame: &StreamTextEvent, emit: impl FnOnce(&StreamTextEvent)) {
    crate::overlay::remember_sent(StreamTextEvent::NAME, frame);
    emit(frame);
}

/// Runs `send` on the main thread, where overlay shows are sent from: an event
/// from here never overtakes the show it belongs to, which would drop it.
fn in_show_order(app: &AppHandle, send: impl FnOnce() + Send + 'static) {
    if let Err(e) = app.run_on_main_thread(send) {
        log::warn!("Could not reach the main thread for the overlay: {e}");
    }
}

/// Puts the overlay into its spinner state for `kind` of work.
pub(super) fn emit_working_phase(app: &AppHandle, kind: StreamWorkKind) {
    let event = StreamPhaseEvent {
        kind: Some(kind),
        phase: StreamPhase::Working,
    };
    let handle = app.clone();
    in_show_order(app, move || {
        crate::overlay::remember_sent(StreamPhaseEvent::NAME, &event);
        let _ = event.emit(&handle);
    });
}
