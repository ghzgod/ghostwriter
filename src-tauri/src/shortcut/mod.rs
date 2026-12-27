//! Keyboard shortcut management module
//!
//! This module provides a unified interface for keyboard shortcuts with
//! multiple backend implementations:
//!
//! - `tauri`: Uses Tauri's built-in global-shortcut plugin
//! - `native_keys`: Uses the native-keys library for more control
//!
//! The active implementation is determined by the `keyboard_implementation`
//! setting and can be changed at runtime.

mod handler;
pub mod native_keys;
pub mod tauri_impl;

use log::{debug, error, info, warn};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};

use crate::audio_toolkit::{
    builtin_marks, clean_builtin_mark_edits, clean_custom_marks, clean_spoken_patterns, BuiltinMark,
};
use crate::settings::{
    self, get_settings, AutoSubmitKey, BlockedSwap, BuiltinMarkEdit, ChineseScript,
    ClipboardHandling, CloseMatchMode, CustomMark, KeyboardImplementation, LLMPrompt,
    LanguageDetectionMode, NumberFormat, OverlayPosition, OverlayStyle, PasteMethod, PatternTest,
    RestartRemoval, ShortcutActivation, ShortcutBinding, SoundTheme, SpokenPattern, Theme,
    TypingTool, VadBackend, WordAlias,
};
use crate::tray;

// Note: Commands are accessed via shortcut::native_keys:: in lib.rs

/// Initialize shortcuts using the configured implementation. `Err` when no
/// implementation could start, so nothing listens; a single shortcut that
/// could not be registered is only logged.
pub fn init_shortcuts(app: &AppHandle) -> Result<(), String> {
    let user_settings = settings::load_or_create_app_settings(app);

    // Check which implementation to use
    match user_settings.keyboard_implementation {
        KeyboardImplementation::Tauri => {
            repair_bindings(app, KeyboardImplementation::Tauri);
            tauri_impl::init_shortcuts(app);
        }
        KeyboardImplementation::NativeKeys => {
            if let Err(e) = native_keys::init_shortcuts(app) {
                error!("Failed to initialize native-keys shortcuts: {}", e);
                warn!("Falling back to the Tauri global shortcut implementation");
                let engine = KeyboardImplementation::Tauri;
                let (bindings, reset) = bindings_for(&user_settings.bindings, engine);
                // Saved only when it works, so the next launch tries again
                // with the same keys.
                match start_implementation(app, engine, &bindings) {
                    Ok(()) => {
                        settings::update_settings(app, |settings| {
                            settings.keyboard_implementation = engine
                        });
                        save_reset_bindings(app, &bindings, &reset);
                        tell_shortcuts_changed(app);
                    }
                    Err(e) => {
                        error!("The fallback could not take every shortcut either: {e}");
                        return Err(e);
                    }
                }
            }
        }
        KeyboardImplementation::None => {
            info!("Built-in keyboard shortcuts disabled; use CLI flags or signals");
        }
    }
    Ok(())
}

/// What a reconcile pass must do to bring the registered state to the request.
#[cfg(any(not(target_os = "linux"), test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reconcile {
    Register,
    Unregister,
    Nothing,
}

/// The step that moves a held key set from `registered` to `requested`.
#[cfg(any(not(target_os = "linux"), test))]
fn reconcile_step(requested: bool, registered: bool) -> Reconcile {
    match (requested, registered) {
        (true, false) => Reconcile::Register,
        (false, true) => Reconcile::Unregister,
        _ => Reconcile::Nothing,
    }
}

/// A set of shortcuts held only while the recording lifecycle asks for them.
/// `requested` is written synchronously by start/stop so it always holds the
/// latest request; `held` is what is actually registered and with which engine,
/// so a switch or a new cancel key while recording gives back the right keys.
/// Its lock also serializes reconciliation passes.
struct HeldKeys {
    requested: AtomicBool,
    #[cfg(not(target_os = "linux"))]
    held: std::sync::Mutex<Option<(KeyboardImplementation, Vec<ShortcutBinding>)>>,
}

impl HeldKeys {
    const fn new() -> Self {
        Self {
            requested: AtomicBool::new(false),
            #[cfg(not(target_os = "linux"))]
            held: std::sync::Mutex::new(None),
        }
    }

    fn request(&self, hold: bool) {
        self.requested.store(hold, Ordering::SeqCst);
    }

    /// Apply the latest request. `bindings` yields the bindings to hold, or
    /// `None` when they are not available (nothing changes then).
    fn reconcile(
        &self,
        app: &AppHandle,
        label: &str,
        bindings: impl Fn(&AppHandle) -> Option<Vec<ShortcutBinding>>,
    ) {
        // Held keys are disabled on Linux due to instability with dynamic shortcut registration
        #[cfg(target_os = "linux")]
        {
            let _ = (app, label, bindings);
        }

        #[cfg(not(target_os = "linux"))]
        {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            match reconcile_step(self.requested.load(Ordering::SeqCst), held.is_some()) {
                Reconcile::Register => {
                    let Some(list) = bindings(app) else {
                        return;
                    };
                    let settings = get_settings(app);
                    let engine = settings.keyboard_implementation;
                    let list: Vec<ShortcutBinding> = list
                        .iter()
                        .filter_map(|binding| registrable(&settings.bindings, binding))
                        .collect();
                    match register_all(app, engine, &list) {
                        Ok(()) => *held = Some((engine, list)),
                        Err(e) => error!("The {label} keys could not be held: {e}"),
                    }
                }
                Reconcile::Unregister => {
                    let Some((engine, list)) = held.take() else {
                        return;
                    };
                    let left: Vec<ShortcutBinding> = list
                        .into_iter()
                        .filter(|binding| {
                            let result = unregister_with(app, engine, binding.clone());
                            if let Err(e) = &result {
                                error!("Failed to unregister {label} shortcut: {e}");
                            }
                            result.is_err()
                        })
                        .collect();
                    if !left.is_empty() {
                        *held = Some((engine, left));
                    }
                }
                Reconcile::Nothing => {}
            }
        }
    }
}

/// The cancel shortcut: held while the microphone is open.
static CANCEL_HELD: HeldKeys = HeldKeys::new();

/// The Ghost Bar arrow keys: held while the live text overlay is up, so an
/// arrow moves a caret in the Ghost Bar instead of in the app being dictated into.
static GHOST_BAR_ARROWS_HELD: HeldKeys = HeldKeys::new();

/// The four fixed, never persisted, never shown arrow bindings. macOS only.
fn ghost_bar_arrow_bindings() -> Vec<ShortcutBinding> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    ["left", "right", "up", "down"]
        .iter()
        .map(|key| ShortcutBinding {
            id: format!("ghost_bar_{key}"),
            current_binding: (*key).to_string(),
            default_binding: (*key).to_string(),
            name: format!("Ghost Bar {key}"),
            description: "Moves the caret in the Ghost Bar text".to_string(),
        })
        .collect()
}

/// The arrow bindings whose key no shortcut has: one that is taken can't be
/// registered, and must not take the others with it.
fn free_arrows(bindings: &HashMap<String, ShortcutBinding>) -> Vec<ShortcutBinding> {
    ghost_bar_arrow_bindings()
        .into_iter()
        .filter(|arrow| binding_in_use(bindings, &arrow.id, &arrow.current_binding).is_none())
        .collect()
}

/// The arrow key a `ghost_bar_*` binding id stands for.
pub fn ghost_bar_key(binding_id: &str) -> Option<&str> {
    binding_id
        .strip_prefix("ghost_bar_")
        .filter(|key| matches!(*key, "left" | "right" | "up" | "down"))
}

/// Hold the arrow keys (the live text overlay is up and recording).
pub fn request_ghost_bar_arrows(app: &AppHandle) {
    if !cfg!(target_os = "macos") {
        return;
    }
    GHOST_BAR_ARROWS_HELD.request(true);
    schedule_ghost_bar_reconcile(app);
}

/// Give the arrow keys back to the focused app.
pub fn release_ghost_bar_arrows(app: &AppHandle) {
    if !cfg!(target_os = "macos") {
        return;
    }
    GHOST_BAR_ARROWS_HELD.request(false);
    schedule_ghost_bar_reconcile(app);
}

/// Releases the arrows when `session` ends, unless a newer dictation owns them.
pub fn release_ghost_bar_arrows_for(app: &AppHandle, session: u64) {
    if crate::utils::owns_session(session) {
        release_ghost_bar_arrows(app);
    }
}

fn schedule_ghost_bar_reconcile(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        GHOST_BAR_ARROWS_HELD.reconcile(&app, "Ghost Bar arrow", |app| {
            Some(free_arrows(&get_settings(app).bindings))
        });
    });
}

/// Where a dictation is, as far as the cancel shortcut cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CancelPhase {
    /// The microphone is open: Esc cancels, so the cancel binding holds it.
    Recording,
    /// Recording has ended (transcribing, cleanup, a question card, pasting).
    /// The cancel handler ignores Esc now, and a held Esc is swallowed before
    /// any window sees it, so the question card could not be closed with it.
    Stopped,
}

/// Whether the cancel binding may hold its key in `phase`.
fn holds_cancel_key(phase: CancelPhase) -> bool {
    phase == CancelPhase::Recording
}

/// Register the cancel shortcut (called when recording starts)
pub fn register_cancel_shortcut(app: &AppHandle) {
    set_cancel_phase(app, CancelPhase::Recording);
}

/// Unregister the cancel shortcut (called when recording stops or is cancelled)
pub fn unregister_cancel_shortcut(app: &AppHandle) {
    set_cancel_phase(app, CancelPhase::Stopped);
}

fn set_cancel_phase(app: &AppHandle, phase: CancelPhase) {
    let hold = holds_cancel_key(phase);
    // Track recording lifecycle independently of the current implementation so
    // switching implementations mid-recording cannot leave stale fallback state.
    if hold {
        crate::secure_input::register_cancel_fallback(app);
    } else {
        crate::secure_input::unregister_cancel_fallback(app);
    }

    CANCEL_HELD.request(hold);
    schedule_cancel_reconcile(app);
}

/// Releases Esc when the dictation `session` stops recording, unless a newer
/// dictation has started since: its key-down registered the shortcut again,
/// and the old session's stop must not take it away. Also used when the
/// session's pipeline ends.
pub fn unregister_cancel_shortcut_for(app: &AppHandle, session: u64) {
    if crate::utils::owns_session(session) {
        unregister_cancel_shortcut(app);
    }
}

/// Apply the requested cancel state off the calling thread. Start and stop run
/// on the shortcut handler thread, which must not block on registration, so the
/// work is spawned. Spawned tasks may run in any order (a very short recording
/// can see its unregister task run before its register task), so each pass
/// applies the latest request instead of the action that scheduled it.
fn schedule_cancel_reconcile(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        reconcile_cancel_shortcut(&app);
    });
}

fn reconcile_cancel_shortcut(app: &AppHandle) {
    CANCEL_HELD.reconcile(app, "cancel", |app| {
        get_settings(app)
            .bindings
            .get("cancel")
            .cloned()
            .map(|binding| vec![binding])
    });
}

/// What a binding registers with the keyboard backend: its keys, pressed once
/// or twice, or nothing. Nothing when it has no keys, or when Paste Last is a
/// double tap of the dictation keys, which the dictation shortcut's own
/// registration watches for (see `handler`).
pub(crate) fn registrable(
    bindings: &HashMap<String, ShortcutBinding>,
    binding: &ShortcutBinding,
) -> Option<ShortcutBinding> {
    let keys = settings::binding_keys(&binding.current_binding);
    if keys.is_empty() {
        return None;
    }
    if binding.id == settings::PASTE_LAST_ID
        && rides_on_dictation(bindings, &binding.current_binding)
    {
        return None;
    }
    let mut registered = binding.clone();
    registered.current_binding = keys.to_string();
    Some(registered)
}

/// Whether a Paste Last binding is a double tap of the dictation keys.
pub(crate) fn rides_on_dictation(
    bindings: &HashMap<String, ShortcutBinding>,
    paste_last: &str,
) -> bool {
    settings::double_tap_keys(paste_last).is_some_and(|keys| {
        bindings
            .get("transcribe")
            .is_some_and(|t| equal_keys(&t.current_binding, keys))
    })
}

/// Whether the keys of Paste Last set off a dictation on the way down: the
/// dictation keys are modifiers alone, and Paste Last holds them and more.
pub(crate) fn passes_dictation(
    bindings: &HashMap<String, ShortcutBinding>,
    paste_last: &str,
) -> bool {
    bindings.get("transcribe").is_some_and(|dictation| {
        native_keys::fires_within(
            &dictation.current_binding,
            settings::binding_keys(paste_last),
        )
    })
}

/// Whether pressing the keys of `whole` sets off `part` on the way.
pub(crate) fn fires_within(part: &str, whole: &str) -> bool {
    native_keys::fires_within(part, whole)
}

/// One press can set off both bindings. "Ctrl" is either Ctrl key, so it covers
/// the left one too.
pub(crate) fn same_keys(a: &str, b: &str) -> bool {
    equal_keys(a, b) || native_keys::overlap(a, b)
}

/// Every press that sets off one binding sets off the other, whatever the case,
/// order or names of their keys.
fn equal_keys(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let mut keys: Vec<String> = s
            .split('+')
            .map(|k| k.trim().to_lowercase())
            .filter(|k| !k.is_empty())
            .collect();
        keys.sort();
        keys
    };
    let (left, right) = (norm(a), norm(b));
    // One key can go by two names, such as "esc" and "escape".
    !left.is_empty()
        && (left == right || tauri_impl::same_shortcut(a, b) || native_keys::equal(a, b))
}

/// The binding that already presses `keys` the same way, if any. A double tap
/// of exactly the dictation keys is the one shared press allowed: the two
/// presses tell it apart from dictation. Keys that only overlap would paste on
/// presses that are not Paste Last's.
fn binding_in_use(
    bindings: &HashMap<String, ShortcutBinding>,
    id: &str,
    keys: &str,
) -> Option<String> {
    bindings
        .values()
        .filter(|other| other.id != id)
        // Cancel's own keys are never registered on Linux (see `reconcile`).
        .filter(|other| !cfg!(target_os = "linux") || (id != "cancel" && other.id != "cancel"))
        .find(|other| {
            let other_keys = &other.current_binding;
            // On the way to a longer shortcut its modifiers alone go off: Cancel
            // would throw the recording away, or a dictation key would send the
            // one that was to be canceled.
            let (mine, theirs) = (
                settings::binding_keys(keys),
                settings::binding_keys(other_keys),
            );
            if (id == "cancel" || other.id == "cancel")
                && (native_keys::fires_within(mine, theirs)
                    || native_keys::fires_within(theirs, mine))
            {
                return true;
            }
            if !same_keys(
                settings::binding_keys(other_keys),
                settings::binding_keys(keys),
            ) {
                return false;
            }
            let double_here = settings::double_tap_keys(keys).is_some();
            let double_there = settings::double_tap_keys(other_keys).is_some();
            let on_dictation = |paste: &str, other: &str| {
                paste == settings::PASTE_LAST_ID && other == "transcribe"
            };
            double_here == double_there
                || !equal_keys(
                    settings::binding_keys(other_keys),
                    settings::binding_keys(keys),
                )
                || !(on_dictation(id, &other.id) || on_dictation(&other.id, id))
        })
        .map(|other| other.id.clone())
}

/// Register a shortcut using the appropriate implementation
pub fn register_shortcut(app: &AppHandle, binding: ShortcutBinding) -> Result<(), String> {
    let settings = get_settings(app);
    let Some(binding) = registrable(&settings.bindings, &binding) else {
        return Ok(());
    };
    register_with(app, settings.keyboard_implementation, binding)
}

fn register_with(
    app: &AppHandle,
    engine: KeyboardImplementation,
    binding: ShortcutBinding,
) -> Result<(), String> {
    match engine {
        KeyboardImplementation::Tauri => tauri_impl::register_shortcut(app, binding),
        KeyboardImplementation::NativeKeys => native_keys::register_shortcut(app, binding),
        KeyboardImplementation::None => Ok(()),
    }
}

/// Unregister a shortcut using the appropriate implementation
pub fn unregister_shortcut(app: &AppHandle, binding: ShortcutBinding) -> Result<(), String> {
    let settings = get_settings(app);
    let Some(binding) = registrable(&settings.bindings, &binding) else {
        return Ok(());
    };
    unregister_with(app, settings.keyboard_implementation, binding)
}

fn unregister_with(
    app: &AppHandle,
    engine: KeyboardImplementation,
    binding: ShortcutBinding,
) -> Result<(), String> {
    match engine {
        KeyboardImplementation::Tauri => tauri_impl::unregister_shortcut(app, binding),
        KeyboardImplementation::NativeKeys => native_keys::unregister_shortcut(app, binding),
        KeyboardImplementation::None => Ok(()),
    }
}

// ============================================================================
// Binding Management Commands
// ============================================================================

#[derive(Serialize, Type)]
pub struct BindingResponse {
    success: bool,
    binding: Option<ShortcutBinding>,
    error: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub fn change_binding(
    app: AppHandle,
    id: String,
    binding: String,
) -> Result<BindingResponse, String> {
    let binding = binding.trim().to_string();
    if binding.is_empty() && !settings::may_be_unset(&id) {
        return Err("Binding cannot be empty".to_string());
    }
    if !binding.is_empty() {
        let settings = settings::get_settings(&app);
        if let Some(other) = binding_in_use(&settings.bindings, &id, &binding) {
            // The frontend names the other shortcut from this code.
            return Err(format!("in-use:{other}"));
        }
    }

    // Paste Last may ride on the dictation keys, so it follows a change to
    // them: off the old keys before, onto the new ones after.
    let paste_last = (id == "transcribe")
        .then(|| {
            settings::get_settings(&app)
                .bindings
                .get(settings::PASTE_LAST_ID)
                .cloned()
        })
        .flatten();
    if let Some(paste_last) = &paste_last {
        let _ = unregister_shortcut(&app, paste_last.clone());
    }
    let result = change_binding_inner(&app, id, binding);
    if let Some(paste_last) = paste_last {
        if let Err(e) = register_shortcut(&app, paste_last) {
            debug!("Paste Last could not follow the dictation keys: {e}");
        }
    }
    result
}

fn change_binding_inner(
    app: &AppHandle,
    id: String,
    binding: String,
) -> Result<BindingResponse, String> {
    let app = app.clone();
    let settings = settings::get_settings(&app);

    // Get the binding to modify, or create it from defaults if it doesn't exist
    let binding_to_modify = match settings.bindings.get(&id) {
        Some(binding) => binding.clone(),
        None => {
            // Try to get the default binding for this id
            let default_settings = settings::get_default_settings();
            match default_settings.bindings.get(&id) {
                Some(default_binding) => {
                    warn!(
                        "Binding '{}' not found in settings, creating from defaults",
                        id
                    );
                    default_binding.clone()
                }
                None => {
                    let error_msg = format!("Binding with id '{}' not found in defaults", id);
                    warn!("change_binding error: {}", error_msg);
                    return Ok(BindingResponse {
                        success: false,
                        binding: None,
                        error: Some(error_msg),
                    });
                }
            }
        }
    };

    // If this is the cancel binding, just update the settings and return
    // It's managed dynamically, so we don't register/unregister here
    if id == "cancel" {
        if let Some(mut b) = settings.bindings.get(&id).cloned() {
            // Registered only while recording, when it is too late to say no.
            if !binding.is_empty() {
                validate_shortcut_for_implementation(&binding, settings.keyboard_implementation)?;
            }
            b.current_binding = binding;
            settings::update_settings(&app, |settings| {
                settings.bindings.insert(id.clone(), b.clone())
            });
            crate::secure_input::reconcile_fallback(&app);
            return Ok(BindingResponse {
                success: true,
                binding: Some(b.clone()),
                error: None,
            });
        }
    }

    // Unregister the existing binding
    if let Err(e) = unregister_shortcut(&app, binding_to_modify.clone()) {
        let error_msg = format!("Failed to unregister shortcut: {}", e);
        error!("change_binding error: {}", error_msg);
    }

    // Clearing the optional shortcut: nothing to validate or register.
    if binding.is_empty() {
        let mut cleared = binding_to_modify.clone();
        cleared.current_binding = String::new();
        settings::update_settings(&app, |settings| {
            settings.bindings.insert(id, cleared.clone())
        });
        crate::secure_input::reconcile_fallback(&app);
        return Ok(BindingResponse {
            success: true,
            binding: Some(cleared),
            error: None,
        });
    }

    // Validate the new shortcut for the current keyboard implementation
    if settings::double_tap_keys(&binding).is_some() && id != settings::PASTE_LAST_ID {
        restore_registration(&app, &binding_to_modify);
        return Err("Only Paste Last can be a double tap".to_string());
    }
    if let Err(e) = validate_shortcut_for_implementation(
        settings::binding_keys(&binding),
        settings.keyboard_implementation,
    ) {
        warn!("change_binding validation error: {}", e);
        restore_registration(&app, &binding_to_modify);
        return Err(e);
    }

    // Create an updated binding
    let mut updated_binding = binding_to_modify.clone();
    updated_binding.current_binding = binding;

    // Register the new binding
    if let Err(e) = register_shortcut(&app, updated_binding.clone()) {
        let error_msg = format!("Failed to register shortcut: {}", e);
        error!("change_binding error: {}", error_msg);
        restore_registration(&app, &binding_to_modify);
        return Ok(BindingResponse {
            success: false,
            binding: None,
            error: Some(error_msg),
        });
    }

    // Update the binding in the settings
    // Save the settings and synchronize any active Secure Input shadows.
    settings::update_settings(&app, |settings| {
        settings.bindings.insert(id, updated_binding.clone())
    });
    crate::secure_input::reconcile_fallback(&app);

    // Return the updated binding
    Ok(BindingResponse {
        success: true,
        binding: Some(updated_binding),
        error: None,
    })
}

/// Best-effort re-register of the previous binding after a failed change,
/// so a failure leaves the user's shortcut working exactly as before.
fn restore_registration(app: &AppHandle, binding: &ShortcutBinding) {
    if let Err(e) = register_shortcut(app, binding.clone()) {
        error!(
            "Failed to restore previous binding '{}' ({}): {}",
            binding.id, binding.current_binding, e
        );
    }
}

/// Gives every shortcut the default its engine can register, the one Reset
/// goes back to.
pub(crate) fn show_engine_defaults(settings: &mut settings::AppSettings) {
    let engine = settings.keyboard_implementation;
    for binding in settings.bindings.values_mut() {
        binding.default_binding = engine_default(binding, engine);
    }
}

#[tauri::command]
#[specta::specta]
pub fn reset_binding(app: AppHandle, id: String) -> Result<BindingResponse, String> {
    let binding = settings::get_stored_binding(&settings::get_settings(&app), &id)?;
    let implementation = settings::get_settings(&app).keyboard_implementation;
    let default = engine_default(&binding, implementation);
    change_binding(app, id, default)
}

/// Unregister every binding while the user is recording a new shortcut in
/// the UI, so no existing shortcut can fire, or swallow the keystrokes -
/// mid-capture. The "cancel" binding is untouched: it is managed dynamically
/// by the recording lifecycle.
pub fn suspend_all_shortcuts(app: &AppHandle) {
    for (id, binding) in settings::get_bindings(app) {
        if id == "cancel" {
            continue;
        }
        if let Err(e) = unregister_shortcut(app, binding) {
            debug!(
                "suspend_all_shortcuts: could not unregister '{}': {}",
                id, e
            );
        }
    }
}

/// Re-register every binding from settings after shortcut recording ends.
/// Registering an already-registered shortcut fails cleanly in both
/// implementations, so this is idempotent and safe on every exit path.
pub fn resume_all_shortcuts(app: &AppHandle) {
    let settings = get_settings(app);
    for (id, binding) in &settings.bindings {
        if id == "cancel" {
            continue;
        }
        if let Err(e) = register_shortcut(app, binding.clone()) {
            debug!("resume_all_shortcuts: could not register '{}': {}", id, e);
        }
    }
}

/// Temporarily unregister all bindings while the user is recording a
/// shortcut in the UI. This avoids firing actions while keys are recorded.
#[tauri::command]
#[specta::specta]
pub fn suspend_all_bindings(app: AppHandle) -> Result<(), String> {
    suspend_all_shortcuts(&app);
    Ok(())
}

/// Re-register all bindings after the user has finished recording.
#[tauri::command]
#[specta::specta]
pub fn resume_all_bindings(app: AppHandle) -> Result<(), String> {
    resume_all_shortcuts(&app);
    Ok(())
}

// ============================================================================
// Keyboard Implementation Switching
// ============================================================================

/// Result of changing keyboard implementation
#[derive(Serialize, Type)]
pub struct ImplementationChangeResult {
    pub success: bool,
    /// List of binding IDs that were reset to defaults due to incompatibility
    pub reset_bindings: Vec<String>,
}

/// Change the keyboard implementation with runtime switching.
/// This will unregister all shortcuts from the old implementation,
/// validate shortcuts for the new implementation (resetting invalid ones to defaults),
/// and register them with the new implementation.
#[tauri::command]
#[specta::specta]
pub fn change_keyboard_implementation_setting(
    app: AppHandle,
    implementation: String,
) -> Result<ImplementationChangeResult, String> {
    let current_settings = settings::get_settings(&app);
    let current_impl = current_settings.keyboard_implementation;
    let new_impl = parse_keyboard_implementation(&implementation);

    // If same implementation, nothing to do
    if current_impl == new_impl {
        return Ok(ImplementationChangeResult {
            success: true,
            reset_bindings: vec![],
        });
    }

    info!(
        "Switching keyboard implementation from {:?} to {:?}",
        current_impl, new_impl
    );

    // Unregister all shortcuts from the current implementation
    unregister_all_shortcuts(&app, current_impl);

    // Update the setting
    settings::update_settings(&app, |settings| settings.keyboard_implementation = new_impl);

    // Carbon fallback registrations use the Tauri plugin. Remove them before
    // registering the full Tauri implementation to avoid duplicate conflicts.
    if new_impl == KeyboardImplementation::Tauri {
        crate::secure_input::reconcile_fallback(&app);
    }

    let (bindings, reset_bindings) = bindings_for(&current_settings.bindings, new_impl);
    if let Err(e) = start_implementation(&app, new_impl, &bindings) {
        error!("Could not switch to {new_impl:?}: {e}. Going back to {current_impl:?}.");
        settings::update_settings(&app, |settings| {
            settings.keyboard_implementation = current_impl
        });
        resume_all_shortcuts(&app);
        crate::secure_input::reconcile_fallback(&app);
        return Err(e);
    }
    save_reset_bindings(&app, &bindings, &reset_bindings);
    crate::secure_input::reconcile_fallback(&app);

    // Emit event to notify frontend of the change
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "keyboard_implementation",
            "value": implementation,
            "reset_bindings": reset_bindings
        }),
    );

    info!("Keyboard implementation switched to {:?}", new_impl);

    Ok(ImplementationChangeResult {
        success: true,
        reset_bindings,
    })
}

/// Get the current keyboard implementation
#[tauri::command]
#[specta::specta]
pub fn get_keyboard_implementation(app: AppHandle) -> String {
    let settings = settings::get_settings(&app);
    match settings.keyboard_implementation {
        KeyboardImplementation::Tauri => "tauri".to_string(),
        KeyboardImplementation::NativeKeys => "native_keys".to_string(),
        KeyboardImplementation::None => "none".to_string(),
    }
}

// ============================================================================
// Validation Helpers
// ============================================================================

/// Validate a shortcut for a specific implementation
fn validate_shortcut_for_implementation(
    raw: &str,
    implementation: KeyboardImplementation,
) -> Result<(), String> {
    match implementation {
        KeyboardImplementation::Tauri => tauri_impl::validate_shortcut(raw),
        KeyboardImplementation::NativeKeys => native_keys::validate_shortcut(raw),
        KeyboardImplementation::None => Ok(()),
    }
}

/// Used where an action's factory keys can't be registered by the engine: the
/// Tauri one takes neither a lone nor a side-specific modifier.
const PORTABLE_DICTATION_KEYS: &str = "alt+space";

/// The default keys of a factory binding that `implementation` can register.
fn engine_default(factory: &ShortcutBinding, implementation: KeyboardImplementation) -> String {
    let keys = &factory.default_binding;
    // The spare keys belong to dictation; Cancel's own work everywhere.
    if keys.is_empty()
        || factory.id == "cancel"
        || validate_shortcut_for_implementation(keys, implementation).is_ok()
    {
        keys.clone()
    } else {
        PORTABLE_DICTATION_KEYS.to_string()
    }
}

/// `current` with every shortcut `implementation` can't register replaced by
/// its default for that engine, and the ids that were replaced.
fn bindings_for(
    current: &HashMap<String, ShortcutBinding>,
    implementation: KeyboardImplementation,
) -> (HashMap<String, ShortcutBinding>, Vec<String>) {
    let mut bindings = current.clone();
    let mut reset = Vec::new();
    for (id, factory) in settings::get_default_settings().bindings {
        let binding = bindings
            .entry(id.clone())
            .or_insert_with(|| factory.clone());
        let keys = settings::binding_keys(&binding.current_binding);
        if keys.is_empty() {
            continue;
        }
        if let Err(e) = validate_shortcut_for_implementation(keys, implementation) {
            info!("Shortcut '{id}' is invalid for {implementation:?}: {e}. Resetting to default.");
            binding.current_binding = engine_default(&factory, implementation);
            reset.push(id);
        }
    }
    reset.sort();
    // Two shortcuts on the same keys can't both be registered. The dictation
    // keys stay before Paste Last's, and Cancel's stay before either.
    let mut ids: Vec<String> = bindings
        .keys()
        .filter(|id| *id != "cancel")
        .cloned()
        .collect();
    ids.sort_by_key(|id| (id == "transcribe", id.clone()));
    // A default can be what another shortcut was set to, so that one goes back
    // to its default as well.
    let mut next = 0;
    loop {
        let Some(id) = reset.get(next).cloned() else {
            let clash = ids.iter().find(|id| {
                let keys = &bindings[*id].current_binding;
                !reset.contains(id)
                    && !keys.is_empty()
                    && binding_in_use(&bindings, id, keys).is_some()
            });
            let factory = clash.and_then(|id| settings::get_default_settings().bindings.remove(id));
            let Some(factory) = factory else {
                break;
            };
            info!(
                "Shortcut '{}' has the keys of another. Resetting to default.",
                factory.id
            );
            if let Some(binding) = bindings.get_mut(&factory.id) {
                binding.current_binding = engine_default(&factory, implementation);
            }
            reset.push(factory.id);
            continue;
        };
        let keys = bindings[&id].current_binding.clone();
        let other = (!keys.is_empty())
            .then(|| binding_in_use(&bindings, &id, &keys))
            .flatten()
            .filter(|other| !reset.contains(other));
        let factory =
            other.and_then(|other| settings::get_default_settings().bindings.remove(&other));
        match factory {
            Some(factory) => {
                if let Some(binding) = bindings.get_mut(&factory.id) {
                    binding.current_binding = engine_default(&factory, implementation);
                }
                reset.push(factory.id);
            }
            None => next += 1,
        }
    }
    reset.sort();
    (bindings, reset)
}

/// Save the replaced shortcuts only, onto the latest settings.
fn save_reset_bindings(
    app: &AppHandle,
    bindings: &HashMap<String, ShortcutBinding>,
    reset: &[String],
) {
    if reset.is_empty() {
        return;
    }
    settings::update_settings(app, |settings| {
        for id in reset {
            if let Some(binding) = bindings.get(id) {
                settings.bindings.insert(id.clone(), binding.clone());
            }
        }
    });
}

/// Replace stored shortcuts the engine about to start can't register.
fn repair_bindings(app: &AppHandle, implementation: KeyboardImplementation) {
    let (bindings, reset) = bindings_for(&settings::get_bindings(app), implementation);
    save_reset_bindings(app, &bindings, &reset);
    if !reset.is_empty() {
        tell_shortcuts_changed(app);
    }
}

/// The window can have read the settings before this start changed them.
fn tell_shortcuts_changed(app: &AppHandle) {
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "bindings" }),
    );
}

/// Register every shortcut, or none: a failure takes back the ones already
/// registered.
fn register_or_undo(
    list: &[ShortcutBinding],
    mut register: impl FnMut(ShortcutBinding) -> Result<(), String>,
    mut unregister: impl FnMut(ShortcutBinding),
) -> Result<(), String> {
    for (index, binding) in list.iter().enumerate() {
        if let Err(e) = register(binding.clone()) {
            list[..index].iter().cloned().for_each(&mut unregister);
            return Err(format!("Failed to register shortcut '{}': {e}", binding.id));
        }
    }
    Ok(())
}

/// Start `implementation` with `bindings`, leaving nothing registered on error.
fn start_implementation(
    app: &AppHandle,
    implementation: KeyboardImplementation,
    bindings: &HashMap<String, ShortcutBinding>,
) -> Result<(), String> {
    if implementation == KeyboardImplementation::NativeKeys {
        native_keys::ensure_state(app)?;
    }
    let list: Vec<ShortcutBinding> = bindings
        .values()
        .filter(|binding| binding.id != "cancel")
        .filter_map(|binding| registrable(bindings, binding))
        .collect();
    register_all(app, implementation, &list)
}

/// Registers the whole list with `engine`, or nothing.
fn register_all(
    app: &AppHandle,
    engine: KeyboardImplementation,
    list: &[ShortcutBinding],
) -> Result<(), String> {
    register_or_undo(
        list,
        |binding| register_with(app, engine, binding),
        |binding| {
            if let Err(e) = unregister_with(app, engine, binding) {
                warn!("Failed to take back a shortcut: {e}");
            }
        },
    )
}

/// Parse a keyboard implementation string into the enum
fn parse_keyboard_implementation(s: &str) -> KeyboardImplementation {
    match s {
        "tauri" => KeyboardImplementation::Tauri,
        "native_keys" => KeyboardImplementation::NativeKeys,
        "none" => KeyboardImplementation::None,
        other => {
            warn!(
                "Invalid keyboard implementation '{}', defaulting to tauri",
                other
            );
            KeyboardImplementation::Tauri
        }
    }
}

/// Unregister all shortcuts for the current implementation
fn unregister_all_shortcuts(app: &AppHandle, implementation: KeyboardImplementation) {
    let bindings = settings::get_bindings(app);

    for (id, binding) in &bindings {
        // Skip cancel shortcut as it's dynamically registered
        if id == "cancel" {
            continue;
        }
        let Some(binding) = registrable(&bindings, binding) else {
            continue;
        };

        if let Err(e) = unregister_with(app, implementation, binding) {
            warn!(
                "Failed to unregister shortcut '{}' during switch: {}",
                id, e
            );
        }
    }
}

// ============================================================================
// General Settings Commands
// ============================================================================

#[tauri::command]
#[specta::specta]
pub fn change_shortcut_activation_setting(
    app: AppHandle,
    activation: ShortcutActivation,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.shortcut_activation = activation);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_hold_threshold_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.hold_threshold_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_audio_feedback_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.audio_feedback = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_audio_feedback_volume_setting(app: AppHandle, volume: f32) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.audio_feedback_volume = volume);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_sound_theme_setting(app: AppHandle, theme: String) -> Result<(), String> {
    let parsed = match theme.as_str() {
        "marimba" => SoundTheme::Marimba,
        "pop" => SoundTheme::Pop,
        "chime" => SoundTheme::Chime,
        "ghost" => SoundTheme::Ghost,
        "wood" => SoundTheme::Wood,
        "glass" => SoundTheme::Glass,
        "tick" => SoundTheme::Tick,
        "custom" => SoundTheme::Custom,
        other => {
            warn!("Invalid sound theme '{}', defaulting to marimba", other);
            SoundTheme::Marimba
        }
    };
    settings::update_settings(&app, |settings| settings.sound_theme = parsed);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_theme_setting(app: AppHandle, theme: String) -> Result<(), String> {
    let parsed = settings::update_settings(&app, |settings| {
        let parsed = match theme.as_str() {
            "system" => Theme::System,
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            other => {
                warn!("Invalid theme '{}', defaulting to system", other);
                Theme::System
            }
        };
        settings.theme = parsed;
        parsed
    });
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    apply_window_theme(&app, parsed);
    // Notify other webviews (the recording overlay) so they re-apply the palette
    // live, they set `data-theme` on their own document and can't see this one.
    let _ = app.emit("theme-changed", parsed);
    Ok(())
}

/// Applies the appearance setting to the native window chrome (title bar), which
/// CSS `data-theme` cannot reach. `System` clears the override so the window
/// follows the OS. Call this on startup and whenever the setting changes to keep
/// the title bar in sync with the in-app palette.
///
/// On Windows this themes the title bar only. On macOS `set_theme` sets
/// `NSApp.appearance` app-wide, which is what we want here: it darkens the title
/// bar and keeps the overlay in step. Linux is left to `data-theme` alone, since
/// its window theming is backend-dependent and unreliable.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn apply_window_theme(app: &AppHandle, theme: Theme) {
    let window_theme = match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    if let Some(window) = app.get_webview_window("main") {
        if let Err(e) = window.set_theme(window_theme) {
            warn!("Failed to apply window theme: {}", e);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_translate_to_english_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.translate_to_english = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_selected_language_setting(app: AppHandle, language: String) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.selected_language = language.clone()
    });
    tray::update_tray_menu(&app);

    // The tray can change it too; keep the settings window in sync.
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "selected_language",
            "value": language
        }),
    );
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_spoken_languages_setting(
    app: AppHandle,
    languages: Vec<String>,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.spoken_languages = languages);
    tray::update_tray_menu(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_position_setting(app: AppHandle, position: String) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        let parsed = match position.as_str() {
            // "none" is retired (visibility is overlay_style now); fold legacy callers
            // onto Bottom rather than warn.
            "none" | "bottom" => OverlayPosition::Bottom,
            "top" => OverlayPosition::Top,
            "notch" => OverlayPosition::Notch,
            other => {
                warn!("Invalid overlay position '{}', defaulting to bottom", other);
                OverlayPosition::Bottom
            }
        };
        settings.overlay_position = parsed;
    });

    // Whether the overlay shows at all is owned by overlay_style now; position
    // only ever toggles Top/Bottom, so the enabled cache is untouched here.
    // Update overlay position without recreating window
    crate::utils::update_overlay_position(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_style_setting(app: AppHandle, style: String) -> Result<(), String> {
    let parsed = settings::update_settings(&app, |settings| {
        let parsed = match style.as_str() {
            "none" => OverlayStyle::None,
            "minimal" => OverlayStyle::Minimal,
            "live" => OverlayStyle::Live,
            other => {
                warn!("Invalid overlay style '{}', defaulting to minimal", other);
                OverlayStyle::Minimal
            }
        };
        settings.overlay_style = parsed;
        parsed
    });

    // Keep the cached overlay-enabled flag in sync so emit_levels stops (or
    // resumes) emitting on the next audio callback.
    crate::overlay::update_overlay_enabled_cache(parsed != OverlayStyle::None);

    // Reposition in case the window needs to re-center for the new style.
    crate::utils::update_overlay_position(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_color_setting(app: AppHandle, color: String) -> Result<(), String> {
    let normalized = settings::normalize_hex_color(&color)
        .ok_or_else(|| format!("Invalid overlay color '{}', expected #rrggbb", color))?;
    settings::update_settings(&app, |settings| settings.overlay_color = normalized);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_app_icon_color_setting(app: AppHandle, color: String) -> Result<(), String> {
    let normalized = settings::normalize_hex_color(&color)
        .ok_or_else(|| format!("Invalid app icon color '{}', expected #rrggbb", color))?;
    settings::update_settings(&app, |settings| settings.app_icon_color = normalized);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_opacity_setting(app: AppHandle, opacity: u8) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.overlay_opacity = settings::clamp_overlay_opacity(opacity)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_debug_mode_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.debug_mode = enabled);

    // Keep webview log streaming in sync: the live log viewer only exists in
    // debug mode, so logs are forwarded to the frontend only while it is on.
    crate::WEBVIEW_LOG_STREAMING.store(enabled, std::sync::atomic::Ordering::Relaxed);
    crate::decision_trace::set_enabled(enabled);

    // Emit event to notify frontend of debug mode change
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "debug_mode",
            "value": enabled
        }),
    );

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_start_hidden_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.start_hidden = enabled);

    // Notify frontend
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "start_hidden",
            "value": enabled
        }),
    );

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_autostart_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    // Saved only once the system took it, so the switch shows what will happen.
    crate::autostart::apply_autostart(&app, enabled, true)?;

    crate::autostart::save_choice(&app, enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_update_checks_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    if settings::update_checks_forced_disabled() {
        return Err(
            "Update checks are disabled by system configuration (GHOSTWRITER_DISABLE_UPDATER)"
                .into(),
        );
    }

    settings::update_settings(&app, |settings| settings.update_checks_enabled = enabled);

    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "update_checks_enabled",
            "value": enabled
        }),
    );

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_update_checks_automatic_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    if settings::update_checks_forced_disabled() {
        return Err(
            "Update checks are disabled by system configuration (GHOSTWRITER_DISABLE_UPDATER)"
                .into(),
        );
    }

    settings::update_settings(&app, |settings| settings.update_checks_automatic = enabled);

    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "update_checks_automatic",
            "value": enabled
        }),
    );

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_show_whats_new_on_update_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.show_whats_new_on_update = enabled);

    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "show_whats_new_on_update",
            "value": enabled
        }),
    );

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_whats_new_last_seen_version_setting(
    app: AppHandle,
    version: String,
) -> Result<(), String> {
    let version = version.trim().to_string();
    settings::update_settings(&app, |settings| {
        settings.whats_new_last_seen_version = version.clone()
    });

    let _ = app.emit(
        "settings-changed",
        serde_json::json!({
            "setting": "whats_new_last_seen_version",
            "value": version
        }),
    );

    Ok(())
}

/// A write to the dictionary may settle conflicts but never make one. The
/// Dictionary page checks first; this is the backstop for every other caller.
fn refuse_new_conflict(
    before: (&[String], &[WordAlias]),
    after: (&[String], &[WordAlias]),
) -> Result<(), String> {
    let fresh = settings::new_conflicts(before, after);
    if fresh.is_empty() {
        return Ok(());
    }
    log::debug!(
        "Refused a dictionary change that would add {} conflict(s)",
        fresh.len()
    );
    Err(format!(
        "That change conflicts with \"{}\" in the Dictionary",
        fresh[0].other
    ))
}

/// Saves an edit of the dictionary in one write, so a refused edit changes
/// nothing. The words and phrases are checked together: renaming an entry to a
/// phrase it no longer has is not a conflict. What was learned since the page
/// read the dictionary stays.
#[tauri::command]
#[specta::specta]
pub fn save_dictionary(app: AppHandle, edit: settings::DictionaryEdit) -> Result<(), String> {
    let mut stale = false;
    // On disk before this returns: the page forgets the learned words it
    // renamed next.
    settings::try_update_settings_saved(&app, |settings| {
        stale = edit.is_stale(settings);
        let (words, aliases) = (settings.custom_words.clone(), settings.word_aliases.clone());
        let swaps =
            |s: &settings::AppSettings| (s.suggested_swaps.clone(), s.blocked_swaps.clone());
        let before = swaps(settings);
        edit.apply(settings);
        // The page did not make this change itself.
        stale |= swaps(settings) != before;
        refuse_new_conflict(
            (&words, &aliases),
            (&settings.custom_words, &settings.word_aliases),
        )
    })?;
    if stale {
        let _ = app.emit(
            "settings-changed",
            serde_json::json!({ "setting": "word_aliases" }),
        );
    }
    Ok(())
}

/// The built-in spoken marks, in the order they are listed.
#[tauri::command]
#[specta::specta]
pub fn get_builtin_marks() -> Vec<BuiltinMark> {
    builtin_marks()
}

/// Replaces the edits to the built-in spoken marks.
#[tauri::command]
#[specta::specta]
pub fn update_builtin_mark_edits(
    app: AppHandle,
    edits: Vec<BuiltinMarkEdit>,
) -> Result<(), String> {
    settings::update_settings_saved(&app, |settings| {
        settings.builtin_mark_edits = clean_builtin_mark_edits(edits)
    })
}

/// Replaces the spoken marks the person added.
#[tauri::command]
#[specta::specta]
pub fn update_custom_marks(app: AppHandle, marks: Vec<CustomMark>) -> Result<(), String> {
    settings::update_settings_saved(&app, |settings| {
        settings.custom_marks = clean_custom_marks(marks)
    })
}

/// Replaces the person's spoken patterns. Patterns with a problem are kept so
/// the settings page can show them; the engine skips them.
#[tauri::command]
#[specta::specta]
pub fn update_spoken_patterns(app: AppHandle, patterns: Vec<SpokenPattern>) -> Result<(), String> {
    settings::update_settings_saved(&app, |settings| {
        settings.spoken_patterns = clean_spoken_patterns(patterns)
    })
}

/// Tries one pattern on a sample, enabled or not.
#[tauri::command]
#[specta::specta]
pub fn test_spoken_pattern(pattern: SpokenPattern, sample: String) -> PatternTest {
    crate::audio_toolkit::test_spoken_pattern(&pattern, &sample)
}

/// The example patterns a new install starts with.
#[tauri::command]
#[specta::specta]
pub fn spoken_pattern_examples() -> Vec<SpokenPattern> {
    settings::default_spoken_patterns()
}

/// Sets whether spoken punctuation names are typed as marks.
#[tauri::command]
#[specta::specta]
pub fn change_spoken_punctuation_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.spoken_punctuation = enabled);
    Ok(())
}

/// Sets whether spoken symbol names are typed as symbols.
#[tauri::command]
#[specta::specta]
pub fn change_spoken_symbols_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.spoken_symbols = enabled);
    Ok(())
}

/// Sets whether words repeated from someone are put in quote marks.
#[tauri::command]
#[specta::specta]
pub fn change_quote_direct_speech_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.quote_direct_speech = enabled);
    Ok(())
}

/// Sets whether the words around a name decide between it and an everyday word.
#[tauri::command]
#[specta::specta]
pub fn change_names_by_context_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.names_by_context = enabled);
    Ok(())
}

/// Sets when similar-sounding words are swapped for dictionary words.
#[tauri::command]
#[specta::specta]
pub fn change_close_match_mode_setting(app: AppHandle, mode: CloseMatchMode) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.close_match_mode = mode);
    Ok(())
}

/// Sets how restarted phrases ("if I didn't, if I wouldn't be") are removed.
#[tauri::command]
#[specta::specta]
pub fn change_restart_removal_setting(app: AppHandle, mode: RestartRemoval) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.restart_removal = mode);
    Ok(())
}

/// Sets whether replaced words are marked in the app.
#[tauri::command]
#[specta::specta]
pub fn change_mark_replaced_words_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.mark_replaced_words = enabled);
    Ok(())
}

/// Sets whether a doubtful word is asked about before pasting.
#[tauri::command]
#[specta::specta]
pub fn change_ask_when_unsure_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.ask_when_unsure = enabled);
    Ok(())
}

/// Sets whether word fixes typed into the recording pill teach the learner.
#[tauri::command]
#[specta::specta]
pub fn change_learn_from_edits_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.learn_from_edits = enabled);
    Ok(())
}

/// Sets how readily a doubtful word is asked about.
#[tauri::command]
#[specta::specta]
pub fn change_ask_sensitivity_setting(
    app: AppHandle,
    sensitivity: settings::AskSensitivity,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.ask_sensitivity = sensitivity);
    Ok(())
}

/// Sets how long the question card waits for an answer. A value that is not on
/// offer falls back to the default.
#[tauri::command]
#[specta::specta]
pub fn change_unsure_answer_secs_setting(app: AppHandle, seconds: u32) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.unsure_answer_secs = settings::clamp_unsure_answer_secs(seconds)
    });
    Ok(())
}

/// Sets how long the question card has to appear. A value that is not on offer
/// falls back to the default.
#[tauri::command]
#[specta::specta]
pub fn change_unsure_card_limit_secs_setting(app: AppHandle, seconds: u32) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.unsure_card_limit_secs = settings::clamp_unsure_card_limit_secs(seconds)
    });
    Ok(())
}

/// Sets where the question card appears.
#[tauri::command]
#[specta::specta]
pub fn change_unsure_card_position_setting(
    app: AppHandle,
    position: settings::UnsureCardPosition,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.unsure_card_position = position);
    Ok(())
}

/// Sets how spoken numbers are written.
#[tauri::command]
#[specta::specta]
pub fn change_number_format_setting(app: AppHandle, format: NumberFormat) -> Result<(), String> {
    settings::update_settings_saved(&app, |settings| settings.number_format = format)
}

/// The built-in phrases whose numbers stay words ("nine to five"), for the
/// list where the person can turn each one off.
#[tauri::command]
#[specta::specta]
pub fn get_builtin_number_phrases() -> Vec<String> {
    crate::audio_toolkit::builtin_number_phrases()
}

/// Replaces the list of undone swaps.
#[tauri::command]
#[specta::specta]
pub fn update_blocked_swaps(app: AppHandle, swaps: Vec<BlockedSwap>) -> Result<(), String> {
    settings::update_settings_saved(&app, |settings| settings.blocked_swaps = swaps)
}

#[tauri::command]
#[specta::specta]
pub fn change_word_correction_threshold_setting(
    app: AppHandle,
    threshold: f64,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.word_correction_threshold = threshold
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_language_detection_setting(
    app: AppHandle,
    mode: LanguageDetectionMode,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.language_detection = mode);
    tray::update_tray_menu(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_language_detection_window_setting(app: AppHandle, secs: u32) -> Result<(), String> {
    let (min, max) = settings::LANGUAGE_DETECTION_WINDOW_SECS.into_inner();
    settings::update_settings(&app, |settings| {
        settings.language_detection_window_secs = secs.clamp(min, max)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_extra_recording_buffer_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.extra_recording_buffer_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_cancel_when_nothing_heard_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.cancel_when_nothing_heard = enabled
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_silence_timeout_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.silence_timeout_enabled = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_silence_timeout_secs_setting(app: AppHandle, secs: u32) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.silence_timeout_secs = settings::clamp_silence_timeout_secs(secs)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_delay_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.paste_delay_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_delay_after_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.paste_delay_after_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_reliable_paste_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.reliable_paste = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_method_setting(app: AppHandle, method: String) -> Result<(), String> {
    let parsed = match method.as_str() {
        "ctrl_v" => PasteMethod::CtrlV,
        "direct" => PasteMethod::Direct,
        "none" => PasteMethod::None,
        "shift_insert" => PasteMethod::ShiftInsert,
        "ctrl_shift_v" => PasteMethod::CtrlShiftV,
        "external_script" => PasteMethod::ExternalScript,
        other => {
            warn!("Invalid paste method '{}', defaulting to ctrl_v", other);
            PasteMethod::CtrlV
        }
    };
    settings::update_settings(&app, |settings| settings.paste_method = parsed);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_available_typing_tools() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        crate::clipboard::get_available_typing_tools()
    }
    #[cfg(not(target_os = "linux"))]
    {
        vec!["auto".to_string()]
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_typing_tool_setting(app: AppHandle, tool: String) -> Result<(), String> {
    let parsed = match tool.as_str() {
        "auto" => TypingTool::Auto,
        "wtype" => TypingTool::Wtype,
        "kwtype" => TypingTool::Kwtype,
        "dotool" => TypingTool::Dotool,
        "ydotool" => TypingTool::Ydotool,
        "xdotool" => TypingTool::Xdotool,
        other => {
            warn!("Invalid typing tool '{}', defaulting to auto", other);
            TypingTool::Auto
        }
    };
    settings::update_settings(&app, |settings| settings.typing_tool = parsed);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_external_script_path_setting(
    app: AppHandle,
    path: Option<String>,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.external_script_path = path);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_clipboard_handling_setting(app: AppHandle, handling: String) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        let parsed = match handling.as_str() {
            "dont_modify" => ClipboardHandling::DontModify,
            "copy_to_clipboard" => ClipboardHandling::CopyToClipboard,
            other => {
                warn!(
                    "Invalid clipboard handling '{}', defaulting to dont_modify",
                    other
                );
                ClipboardHandling::DontModify
            }
        };
        settings.clipboard_handling = parsed;
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_auto_submit_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.auto_submit = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_auto_submit_key_setting(app: AppHandle, key: String) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        let parsed = match key.as_str() {
            "enter" => AutoSubmitKey::Enter,
            "ctrl_enter" => AutoSubmitKey::CtrlEnter,
            "cmd_enter" => AutoSubmitKey::CmdEnter,
            other => {
                warn!("Invalid auto submit key '{}', defaulting to enter", other);
                AutoSubmitKey::Enter
            }
        };
        settings.auto_submit_key = parsed;
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.post_process_enabled = enabled);
    // The `transcribe` hotkey cleans when this is on, so there is no shortcut to
    // register; the engine just needs to be up (or down).
    if let Some(cleanup) = app.try_state::<std::sync::Arc<crate::cleanup::CleanupManager>>() {
        cleanup.reconcile();
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_experimental_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.experimental_enabled = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_base_url_setting(
    app: AppHandle,
    provider_id: String,
    base_url: String,
) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        let label = settings
            .post_process_provider(&provider_id)
            .map(|provider| provider.label.clone())
            .ok_or_else(|| format!("Provider '{}' not found", provider_id))?;

        let provider = settings
            .post_process_provider_mut(&provider_id)
            .expect("Provider looked up above must exist");

        if provider.id != "custom" {
            return Err(format!(
                "Provider '{}' does not allow editing the base URL",
                label
            ));
        }

        let moved = crate::llm_client::is_another_server(&provider.base_url, &base_url);
        provider.base_url = base_url;
        // The key belongs to the server it was entered for; a new one never sees it.
        if moved {
            settings
                .post_process_api_keys
                .insert(provider_id, String::new());
        }
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_api_format_setting(
    app: AppHandle,
    provider_id: String,
    api_format: settings::PostProcessApiFormat,
) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        let provider = settings
            .post_process_provider_mut(&provider_id)
            .ok_or_else(|| format!("Provider '{}' not found", provider_id))?;

        if provider.id != "custom" {
            return Err(format!(
                "Provider '{}' does not allow changing the API format",
                provider.label
            ));
        }

        provider.api_format = api_format;
        Ok(())
    })?;
    Ok(())
}

/// Generic helper to validate provider exists
fn validate_provider_exists(
    settings: &settings::AppSettings,
    provider_id: &str,
) -> Result<(), String> {
    if !settings
        .post_process_providers
        .iter()
        .any(|provider| provider.id == provider_id)
    {
        return Err(format!("Provider '{}' not found", provider_id));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_api_key_setting(
    app: AppHandle,
    provider_id: String,
    api_key: String,
) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        validate_provider_exists(settings, &provider_id)?;
        settings.post_process_api_keys.insert(provider_id, api_key);
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_model_setting(
    app: AppHandle,
    provider_id: String,
    model: String,
) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        validate_provider_exists(settings, &provider_id)?;
        settings.post_process_models.insert(provider_id, model);
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn set_post_process_provider(app: AppHandle, provider_id: String) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        validate_provider_exists(settings, &provider_id)?;
        settings.post_process_provider_id = provider_id;
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn add_post_process_prompt(
    app: AppHandle,
    name: String,
    prompt: String,
) -> Result<LLMPrompt, String> {
    let new_prompt = settings::update_settings(&app, |settings| {
        // Generate unique ID using timestamp and random component
        let id = format!("prompt_{}", chrono::Utc::now().timestamp_millis());

        let new_prompt = LLMPrompt {
            id: id.clone(),
            name,
            prompt,
        };

        settings.post_process_prompts.push(new_prompt.clone());
        new_prompt
    });

    Ok(new_prompt)
}

#[tauri::command]
#[specta::specta]
pub fn update_post_process_prompt(
    app: AppHandle,
    id: String,
    name: String,
    prompt: String,
) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        let Some(existing_prompt) = settings
            .post_process_prompts
            .iter_mut()
            .find(|p| p.id == id)
        else {
            return Err(format!("Prompt with id '{}' not found", id));
        };
        existing_prompt.name = name;
        existing_prompt.prompt = prompt;
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn delete_post_process_prompt(app: AppHandle, id: String) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        // Don't allow deleting the last prompt
        if settings.post_process_prompts.len() <= 1 {
            return Err("Cannot delete the last prompt".to_string());
        }

        // Find and remove the prompt
        let original_len = settings.post_process_prompts.len();
        settings.post_process_prompts.retain(|p| p.id != id);

        if settings.post_process_prompts.len() == original_len {
            return Err(format!("Prompt with id '{}' not found", id));
        }

        // If the deleted prompt was selected, select the first one or None
        if settings.post_process_selected_prompt_id.as_ref() == Some(&id) {
            settings.post_process_selected_prompt_id =
                settings.post_process_prompts.first().map(|p| p.id.clone());
        }

        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_post_process_models(
    app: AppHandle,
    provider_id: String,
) -> Result<Vec<String>, String> {
    let settings = settings::get_settings(&app);

    // Find the provider
    let provider = settings
        .post_process_providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| format!("Provider '{}' not found", provider_id))?;

    // Get API key
    let api_key = settings
        .post_process_api_keys
        .get(&provider_id)
        .cloned()
        .unwrap_or_default();

    // Skip fetching if no API key for providers that typically need one
    if api_key.trim().is_empty() && provider.id != "custom" {
        return Err(format!(
            "API key is required for {}. Please add an API key to list available models.",
            provider.label
        ));
    }

    crate::llm_client::fetch_provider_models(provider, api_key).await
}

#[tauri::command]
#[specta::specta]
pub fn set_post_process_selected_prompt(app: AppHandle, id: String) -> Result<(), String> {
    settings::try_update_settings(&app, |settings| -> Result<(), String> {
        // Verify the prompt exists
        if !settings.post_process_prompts.iter().any(|p| p.id == id) {
            return Err(format!("Prompt with id '{}' not found", id));
        }

        settings.post_process_selected_prompt_id = Some(id);
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_mute_while_recording_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.mute_while_recording = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_pause_media_while_recording_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.pause_media_while_recording = enabled
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_append_trailing_space_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.append_trailing_space = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_lazy_stream_close_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.lazy_stream_close = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_vad_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.vad_enabled = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_long_form_chunking_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.long_form_chunking = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn change_vad_backend_setting(app: AppHandle, backend: VadBackend) -> Result<(), String> {
    if settings::get_settings(&app).vad_backend == backend {
        return Ok(());
    }

    // Construct/swap the detector and, when necessary, reopen cpal away from
    // the webview thread. Persist only after the runtime change succeeds so a
    // rejected in-progress switch or failed microphone reopen rolls back cleanly.
    let manager = app
        .state::<std::sync::Arc<crate::managers::audio::AudioRecordingManager>>()
        .inner()
        .clone();
    tokio::task::spawn_blocking(move || manager.update_vad_backend(backend))
        .await
        .map_err(|e| format!("audio task join failed: {e}"))?
        .map_err(|e| format!("Failed to update VAD backend: {e}"))?;

    settings::update_settings(&app, |current_settings| {
        current_settings.vad_backend = backend
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_filler_word_removal_enabled_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| {
        settings.filler_word_removal_enabled = enabled
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_chinese_script_setting(app: AppHandle, script: ChineseScript) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.chinese_script = script);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_app_language_setting(app: AppHandle, language: String) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.app_language = language.clone());

    // Refresh the tray menu with the new language
    tray::update_tray_menu(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_show_tray_icon_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.show_tray_icon = enabled);

    // Apply change immediately
    tray::set_tray_visibility(&app, enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_close_window_action_setting(
    app: AppHandle,
    action: settings::CloseWindowAction,
) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.close_window_action = action);
    Ok(())
}

/// Save accelerator settings and make the next model use reload with them.
/// The currently running transcription, if any, keeps its existing engine.
fn save_accelerator_and_reload_next_use(
    app: &AppHandle,
    change: impl FnOnce(&mut settings::AppSettings),
) {
    settings::update_settings(app, change);

    let tm = app.state::<std::sync::Arc<crate::managers::transcription::TranscriptionManager>>();
    tm.reload_model_on_next_use();
}

#[tauri::command]
#[specta::specta]
pub fn change_transcribe_accelerator_setting(
    app: AppHandle,
    accelerator: settings::TranscribeAcceleratorSetting,
) -> Result<(), String> {
    save_accelerator_and_reload_next_use(&app, |s| s.transcribe_accelerator = accelerator);
    app.state::<std::sync::Arc<crate::managers::transcription::TranscriptionManager>>()
        .retry_transcribe_gpu("the transcribe.cpp accelerator setting changed");
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_transcribe_gpu_device(app: AppHandle, device: Option<String>) -> Result<(), String> {
    save_accelerator_and_reload_next_use(&app, |s| s.transcribe_gpu_device = device);
    app.state::<std::sync::Arc<crate::managers::transcription::TranscriptionManager>>()
        .retry_transcribe_gpu("the transcribe.cpp GPU device setting changed");
    Ok(())
}

/// Return which accelerators and GPU devices are available for this build.
///
/// First-call cost is dominated by enumerating GPU devices through the
/// transcribe.cpp Metal/Vulkan backend, which loads dynamic libraries and
/// probes hardware. Run it on the blocking pool so the webview thread
/// stays responsive, see also the startup pre-warm in `lib.rs`.
#[tauri::command]
#[specta::specta]
pub async fn get_available_accelerators(
    app: AppHandle,
) -> crate::managers::transcription::AvailableAccelerators {
    tauri::async_runtime::spawn_blocking(move || {
        let tm =
            app.state::<std::sync::Arc<crate::managers::transcription::TranscriptionManager>>();
        crate::managers::transcription::get_available_accelerators(&tm)
    })
    .await
    .expect("get_available_accelerators panicked")
}

#[cfg(test)]
mod tests {
    use super::{
        binding_in_use, free_arrows, ghost_bar_arrow_bindings, ghost_bar_key, holds_cancel_key,
        reconcile_step, refuse_new_conflict, registrable, CancelPhase, Reconcile,
    };
    use crate::settings::{ShortcutBinding, WordAlias, PASTE_LAST_ID};
    use ghostwriter_keys::Hotkey;
    use std::collections::HashMap;
    use tauri_plugin_global_shortcut::Shortcut;

    fn bindings(pairs: &[(&str, &str)]) -> HashMap<String, ShortcutBinding> {
        pairs
            .iter()
            .map(|(id, keys)| {
                let binding = ShortcutBinding {
                    id: id.to_string(),
                    name: String::new(),
                    description: String::new(),
                    default_binding: String::new(),
                    current_binding: keys.to_string(),
                };
                (id.to_string(), binding)
            })
            .collect()
    }

    #[test]
    fn a_word_can_take_the_name_of_a_phrase_it_gives_up() {
        let alias = |word: &str, heard: &[&str]| WordAlias {
            word: word.to_string(),
            heard: heard.iter().map(|h| h.to_string()).collect(),
            replace: None,
            only_with: Vec::new(),
        };
        let before = (
            &["Sun Dial".to_string()][..],
            &[alias("Sun Dial", &["sundyal", "sun dyal"])][..],
        );
        let after = (
            &["sundyal".to_string()][..],
            &[alias("sundyal", &["sun dyal"])][..],
        );
        assert!(refuse_new_conflict(before, after).is_ok());
        // One list at a time, the first half of the same edit is refused.
        assert!(refuse_new_conflict(before, (after.0, before.1)).is_err());
    }

    #[test]
    fn paste_last_registers_its_keys_unless_it_rides_on_dictation() {
        let own = bindings(&[("transcribe", "option_right"), (PASTE_LAST_ID, "double:f5")]);
        let registered = registrable(&own, &own[PASTE_LAST_ID]).expect("its own keys");
        assert_eq!(registered.current_binding, "f5");

        let riding = bindings(&[
            ("transcribe", "option_right"),
            (PASTE_LAST_ID, "double:Option_Right"),
        ]);
        assert!(registrable(&riding, &riding[PASTE_LAST_ID]).is_none());
        assert!(registrable(&riding, &riding["transcribe"]).is_some());

        let unset = bindings(&[(PASTE_LAST_ID, "")]);
        assert!(registrable(&unset, &unset[PASTE_LAST_ID]).is_none());
    }

    #[test]
    fn a_shortcut_cannot_take_keys_another_already_presses() {
        let taken = bindings(&[("transcribe", "option_right"), ("cancel", "escape")]);
        assert_eq!(
            binding_in_use(&taken, PASTE_LAST_ID, "option_right").as_deref(),
            Some("transcribe")
        );
        assert_eq!(
            binding_in_use(&taken, PASTE_LAST_ID, "double:escape").as_deref(),
            // Cancel has no shortcut of its own on Linux.
            (!cfg!(target_os = "linux")).then_some("cancel")
        );
        assert_eq!(
            binding_in_use(&taken, PASTE_LAST_ID, "shift+command+v").as_deref(),
            None
        );
        // A double tap that covers only some of the dictation presses, or more
        // than them, would paste on a press that is not its own.
        for (dictation, paste) in [
            ("ctrl+space", "double:ctrl_left+space"),
            ("ctrl_left+space", "double:ctrl+space"),
        ] {
            let own = bindings(&[("transcribe", dictation), (PASTE_LAST_ID, paste)]);
            assert_eq!(
                binding_in_use(&own, PASTE_LAST_ID, paste).as_deref(),
                Some("transcribe")
            );
            assert_eq!(
                binding_in_use(&own, "transcribe", dictation).as_deref(),
                Some(PASTE_LAST_ID)
            );
            assert!(registrable(&own, &own[PASTE_LAST_ID]).is_some());
        }
        // Cancel on a modifier would go off on the way to a longer shortcut.
        if !cfg!(target_os = "linux") {
            let own = bindings(&[("transcribe", "option_left+d"), ("cancel", "option_left")]);
            assert_eq!(
                binding_in_use(&own, "cancel", "option_left").as_deref(),
                Some("transcribe")
            );
            assert_eq!(
                binding_in_use(&own, "transcribe", "option+d").as_deref(),
                Some("cancel")
            );
            assert_eq!(binding_in_use(&own, "transcribe", "option_right+d"), None);
            assert_eq!(binding_in_use(&own, "cancel", "shift"), None);
            let own = bindings(&[("transcribe", "option_left"), ("cancel", "escape")]);
            assert_eq!(
                binding_in_use(&own, "cancel", "option_left+c").as_deref(),
                Some("transcribe")
            );
        }
        // An arrow that is a shortcut stays one; the Ghost Bar takes the rest.
        let left = bindings(&[(PASTE_LAST_ID, "left")]);
        let free: Vec<_> = free_arrows(&left)
            .into_iter()
            .map(|b| b.current_binding)
            .collect();
        if cfg!(target_os = "macos") {
            assert_eq!(free, ["right", "up", "down"]);
        }
        // macOS sends Fn with Home, held or not.
        let home = bindings(&[("transcribe", "home")]);
        assert_eq!(
            binding_in_use(&home, PASTE_LAST_ID, "fn+home").as_deref(),
            Some("transcribe")
        );
        assert_eq!(binding_in_use(&home, PASTE_LAST_ID, "double:fn+home"), None);
        let riding = bindings(&[("transcribe", "home"), (PASTE_LAST_ID, "double:fn+home")]);
        assert!(registrable(&riding, &riding[PASTE_LAST_ID]).is_none());
        // Order and case don't make keys different.
        let combo = bindings(&[("transcribe", "command+shift+space")]);
        assert_eq!(
            binding_in_use(&combo, PASTE_LAST_ID, "Shift+Command+Space").as_deref(),
            Some("transcribe")
        );
    }

    #[test]
    fn a_double_tap_of_the_dictation_keys_is_allowed_both_ways() {
        let taken = bindings(&[("transcribe", "option_right")]);
        assert_eq!(
            binding_in_use(&taken, PASTE_LAST_ID, "double:option_right"),
            None
        );
        let riding = bindings(&[("transcribe", "f5"), (PASTE_LAST_ID, "double:option_right")]);
        assert_eq!(binding_in_use(&riding, "transcribe", "option_right"), None);
    }

    #[test]
    fn cancel_binding_holds_esc_only_while_recording() {
        assert!(holds_cancel_key(CancelPhase::Recording));
        // Once recording stops, Esc must reach the Ask When Unsure card.
        assert!(!holds_cancel_key(CancelPhase::Stopped));
    }

    #[test]
    fn compound_shortcut_keys_parse_on_both_backends() {
        for key in [
            "scrolllock",
            "capslock",
            "numlock",
            "pageup",
            "pagedown",
            "printscreen",
        ] {
            assert!(key.parse::<Shortcut>().is_ok(), "Tauri rejected {key}");
            assert!(key.parse::<Hotkey>().is_ok(), "NativeKeys rejected {key}");
        }
    }

    #[test]
    fn reconcile_step_moves_registered_toward_requested() {
        assert_eq!(reconcile_step(true, false), Reconcile::Register);
        assert_eq!(reconcile_step(false, true), Reconcile::Unregister);
        assert_eq!(reconcile_step(true, true), Reconcile::Nothing);
        assert_eq!(reconcile_step(false, false), Reconcile::Nothing);
    }

    #[test]
    fn ghost_bar_arrow_bindings_parse_on_both_backends() {
        for key in ["left", "right", "up", "down"] {
            assert!(key.parse::<Shortcut>().is_ok(), "Tauri rejected {key}");
            assert!(key.parse::<Hotkey>().is_ok(), "NativeKeys rejected {key}");
        }
        if cfg!(target_os = "macos") {
            let bindings = ghost_bar_arrow_bindings();
            assert_eq!(bindings.len(), 4);
            for binding in &bindings {
                let key = ghost_bar_key(&binding.id).expect("ghost_bar id");
                assert_eq!(binding.current_binding, key);
                assert!(binding.current_binding.parse::<Hotkey>().is_ok());
            }
        } else {
            assert!(ghost_bar_arrow_bindings().is_empty());
        }
    }

    #[test]
    fn ghost_bar_key_only_accepts_arrow_ids() {
        assert_eq!(ghost_bar_key("ghost_bar_left"), Some("left"));
        assert_eq!(ghost_bar_key("ghost_bar_down"), Some("down"));
        assert_eq!(ghost_bar_key("ghost_bar_home"), None);
        assert_eq!(ghost_bar_key("cancel"), None);
    }
}

#[cfg(test)]
mod engine_switch_tests {
    use super::*;

    #[test]
    fn every_factory_shortcut_has_a_default_both_engines_accept() {
        for implementation in [
            KeyboardImplementation::Tauri,
            KeyboardImplementation::NativeKeys,
        ] {
            for (id, factory) in settings::get_default_settings().bindings {
                let keys = engine_default(&factory, implementation);
                assert!(
                    keys.is_empty()
                        || validate_shortcut_for_implementation(&keys, implementation).is_ok(),
                    "{id} {keys}"
                );
            }
        }
    }

    #[test]
    fn a_lone_modifier_is_replaced_for_the_tauri_engine() {
        let mut current = settings::get_default_settings().bindings;
        current.get_mut("transcribe").unwrap().current_binding = "option_left".into();
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::Tauri);
        assert_eq!(reset, vec!["transcribe".to_string()]);
        let keys = &bindings["transcribe"].current_binding;
        assert!(validate_shortcut_for_implementation(keys, KeyboardImplementation::Tauri).is_ok());
    }

    #[test]
    fn cancel_goes_back_to_its_own_default() {
        let mut current = settings::get_default_settings().bindings;
        current.get_mut("cancel").unwrap().current_binding = "option_left".into();
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::Tauri);
        assert!(reset.contains(&"cancel".to_string()), "{reset:?}");
        assert_eq!(bindings["cancel"].current_binding, "escape");
        let (_, reset) = bindings_for(&bindings, KeyboardImplementation::Tauri);
        assert!(!reset.contains(&"cancel".to_string()), "{reset:?}");
    }

    // Cancel has no shortcut of its own on Linux.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn two_saved_shortcuts_on_one_key_are_told_apart() {
        let mut current = settings::get_default_settings().bindings;
        current.get_mut("cancel").unwrap().current_binding = "escape".into();
        current.get_mut("transcribe").unwrap().current_binding = "esc".into();
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::Tauri);
        assert_eq!(reset, vec!["transcribe".to_string()]);
        assert_eq!(bindings["cancel"].current_binding, "escape");
        assert_eq!(
            bindings["transcribe"].current_binding,
            engine_default(&current["transcribe"], KeyboardImplementation::Tauri)
        );
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::NativeKeys);
        assert_eq!(reset, vec!["transcribe".to_string()]);
        assert_eq!(bindings["cancel"].current_binding, "escape");
    }

    #[test]
    fn dictation_keeps_the_keys_that_paste_last_shares() {
        let mut current = settings::get_default_settings().bindings;
        current.get_mut("transcribe").unwrap().current_binding = "ctrl+shift+d".into();
        current
            .get_mut(settings::PASTE_LAST_ID)
            .unwrap()
            .current_binding = "shift+ctrl+d".into();
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::Tauri);
        assert_eq!(reset, vec![settings::PASTE_LAST_ID.to_string()]);
        assert_eq!(bindings["transcribe"].current_binding, "ctrl+shift+d");
    }

    #[test]
    fn the_default_shown_is_the_one_reset_goes_back_to() {
        let mut settings = settings::get_default_settings();
        settings.keyboard_implementation = KeyboardImplementation::Tauri;
        show_engine_defaults(&mut settings);
        let keys = &settings.bindings["transcribe"].default_binding;
        assert!(validate_shortcut_for_implementation(keys, KeyboardImplementation::Tauri).is_ok());
        assert_eq!(settings.bindings["cancel"].default_binding, "escape");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_default_that_another_shortcut_uses_resets_that_one_too() {
        let mut current = settings::get_default_settings().bindings;
        current.get_mut("cancel").unwrap().current_binding = "option_left".into();
        current.get_mut("transcribe").unwrap().current_binding = "esc".into();
        let (bindings, reset) = bindings_for(&current, KeyboardImplementation::Tauri);
        assert_eq!(reset, vec!["cancel".to_string(), "transcribe".to_string()]);
        assert_eq!(bindings["cancel"].current_binding, "escape");
        for (id, binding) in &bindings {
            let taken = binding_in_use(&bindings, id, &binding.current_binding);
            assert_eq!(taken, None, "{id}");
        }
    }

    #[test]
    fn one_key_by_two_names_is_the_same_key() {
        assert!(same_keys("esc", "escape"));
        assert!(same_keys("Shift+esc", "shift+escape"));
        assert!(!same_keys("esc", "shift+escape"));
        assert!(!same_keys("option_left", "option_right"));
        // Either Ctrl key is also the left one.
        assert!(same_keys("ctrl+space", "ctrl_left+space"));
        assert!(!same_keys("ctrl_left+space", "ctrl_right+space"));
        assert!(!same_keys("ctrl+space", "ctrl_left+shift+space"));
        assert!(!same_keys("", ""));
    }

    #[test]
    fn one_failed_registration_takes_back_the_others() {
        let factory = settings::get_default_settings().bindings;
        let list = vec![factory["transcribe"].clone(), factory["cancel"].clone()];
        let mut registered = Vec::new();
        let taken_back = std::cell::RefCell::new(Vec::new());
        let out = register_or_undo(
            &list,
            |b| {
                if b.id == "cancel" {
                    return Err("taken".to_string());
                }
                registered.push(b.id);
                Ok(())
            },
            |b| taken_back.borrow_mut().push(b.id),
        );
        assert!(out.is_err());
        assert_eq!(registered, *taken_back.borrow());
    }
}
