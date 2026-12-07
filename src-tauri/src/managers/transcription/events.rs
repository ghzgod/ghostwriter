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
pub(super) fn emit_stream_text(handle: &AppHandle, settled: &str, provisional: &str) {
    crate::unsure::note_preview(settled, provisional);
    let frame = StreamTextEvent {
        committed: settled.to_owned(),
        tentative: provisional.to_owned(),
    };
    let _ = frame.emit(handle);
}

/// Puts the overlay into its spinner state for `kind` of work.
pub(super) fn emit_working_phase(app: &AppHandle, kind: StreamWorkKind) {
    let event = StreamPhaseEvent {
        kind: Some(kind),
        phase: StreamPhase::Working,
    };
    let _ = event.emit(app);
}
