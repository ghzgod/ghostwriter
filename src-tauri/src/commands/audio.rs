use crate::audio_feedback;
use crate::audio_toolkit::audio::list_output_devices;
use crate::managers::audio::{AudioRecordingManager, MicrophoneMode};
use crate::settings::{get_settings, update_settings};
use log::warn;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

#[cfg(target_os = "windows")]
use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    RegKey, HKEY,
};

#[derive(Serialize, Type)]
pub struct CustomSounds {
    start: bool,
    stop: bool,
}

/// Settings store "no choice" as `None`; the page calls it `"default"`.
fn to_choice(name: String) -> Option<String> {
    (name != "default").then_some(name)
}

fn from_choice(choice: Option<String>) -> String {
    choice.unwrap_or_else(|| "default".to_string())
}

/// `devices` behind the explicit "Default" entry every picker starts with.
fn with_default_entry(devices: impl IntoIterator<Item = AudioDevice>) -> Vec<AudioDevice> {
    let mut result = vec![AudioDevice {
        index: "default".to_string(),
        name: "Default".to_string(),
        is_default: true,
    }];
    result.extend(devices);
    result
}

/// Flattens a blocking task's join failure into the page's error string.
fn joined<T>(result: Result<T, tokio::task::JoinError>) -> Result<T, String> {
    result.map_err(|e| format!("audio task join failed: {e}"))
}

fn custom_sound_exists(app: &AppHandle, sound_type: &str) -> bool {
    crate::portable::resolve_app_data(app, &format!("custom_{}.wav", sound_type))
        .is_ok_and(|path| path.exists())
}

#[tauri::command]
#[specta::specta]
pub fn check_custom_sounds(app: AppHandle) -> CustomSounds {
    CustomSounds {
        start: custom_sound_exists(&app, "start"),
        stop: custom_sound_exists(&app, "stop"),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct AudioDevice {
    pub index: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "snake_case")]
pub enum PermissionAccess {
    Allowed,
    Denied,
    Unknown,
}

#[derive(Serialize, Deserialize, Debug, Clone, Type)]
pub struct WindowsMicrophonePermissionStatus {
    pub supported: bool,
    pub overall_access: PermissionAccess,
    pub device_access: PermissionAccess,
    pub app_access: PermissionAccess,
    pub desktop_app_access: PermissionAccess,
}

#[cfg(target_os = "windows")]
fn read_registry_permission_access(root_hkey: HKEY, path: &str) -> PermissionAccess {
    let root = RegKey::predef(root_hkey);
    let Ok(key) = root.open_subkey(path) else {
        return PermissionAccess::Unknown;
    };

    let Ok(value) = key.get_value::<String, _>("Value") else {
        return PermissionAccess::Unknown;
    };

    match value.to_ascii_lowercase().as_str() {
        "allow" => PermissionAccess::Allowed,
        "deny" => PermissionAccess::Denied,
        _ => PermissionAccess::Unknown,
    }
}

#[cfg(target_os = "windows")]
fn get_windows_microphone_permission_status_impl() -> WindowsMicrophonePermissionStatus {
    const MICROPHONE_PATH: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";
    const DESKTOP_APPS_PATH: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone\\NonPackaged";

    let device_access = read_registry_permission_access(HKEY_LOCAL_MACHINE, MICROPHONE_PATH);
    let app_access = read_registry_permission_access(HKEY_CURRENT_USER, MICROPHONE_PATH);
    let desktop_app_access = read_registry_permission_access(HKEY_CURRENT_USER, DESKTOP_APPS_PATH);

    // Ghostwriter is a desktop app, so the NonPackaged key (desktop_app_access) is
    // the relevant permission scope. The UWP master key (app_access) can be
    // "deny" on systems with debloaters (e.g. O&O ShutUp10) without actually
    // blocking desktop app microphone access.
    let overall_access = if device_access == PermissionAccess::Denied {
        PermissionAccess::Denied
    } else if desktop_app_access == PermissionAccess::Denied {
        PermissionAccess::Denied
    } else if desktop_app_access == PermissionAccess::Allowed {
        PermissionAccess::Allowed
    } else if app_access == PermissionAccess::Denied {
        PermissionAccess::Denied
    } else if device_access == PermissionAccess::Allowed && app_access == PermissionAccess::Allowed
    {
        PermissionAccess::Allowed
    } else {
        PermissionAccess::Unknown
    };

    WindowsMicrophonePermissionStatus {
        supported: true,
        overall_access,
        device_access,
        app_access,
        desktop_app_access,
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_windows_microphone_permission_status() -> WindowsMicrophonePermissionStatus {
    #[cfg(target_os = "windows")]
    {
        get_windows_microphone_permission_status_impl()
    }

    #[cfg(not(target_os = "windows"))]
    {
        WindowsMicrophonePermissionStatus {
            supported: false,
            overall_access: PermissionAccess::Unknown,
            device_access: PermissionAccess::Unknown,
            app_access: PermissionAccess::Unknown,
            desktop_app_access: PermissionAccess::Unknown,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn open_microphone_privacy_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::process::Command;
        Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:privacy-microphone"])
            .spawn()
            .map_err(|e| format!("Failed to open Windows microphone privacy settings: {}", e))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
            .spawn()
            .map_err(|e| format!("Failed to open macOS microphone privacy settings: {}", e))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Err(
            "Opening microphone privacy settings is only supported on Windows and macOS"
                .to_string(),
        )
    }
}

#[tauri::command]
#[specta::specta]
pub async fn update_microphone_mode(app: AppHandle, always_on: bool) -> Result<(), String> {
    // Update the audio manager mode. update_mode can stop/start the cpal stream
    // (blocking CoreAudio) and takes the manager std mutexes, run it on a
    // blocking thread, NOT inline on the webview/main run loop (a slow device
    // open/close would freeze the UI).
    let rm = app.state::<Arc<AudioRecordingManager>>().inner().clone();
    let new_mode = if always_on {
        MicrophoneMode::AlwaysOn
    } else {
        MicrophoneMode::OnDemand
    };

    joined(tokio::task::spawn_blocking(move || rm.update_mode(new_mode)).await)?
        .map_err(|e| format!("Failed to update microphone mode: {}", e))?;

    // Saved only once it works, so the switch and the stored value agree.
    update_settings(&app, |settings| settings.always_on_microphone = always_on);
    // Going back to the earlier microphone may have made the window read the
    // settings before this was in them.
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": "always_on_microphone", "value": always_on }),
    );
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_microphone_mode(app: AppHandle) -> Result<bool, String> {
    let settings = get_settings(&app);
    Ok(settings.always_on_microphone)
}

#[tauri::command]
#[specta::specta]
pub async fn get_available_microphones() -> Result<Vec<AudioDevice>, String> {
    // cpal device enumeration can stall, run it off the webview/main run loop.
    joined(
        tokio::task::spawn_blocking(|| {
            let devices = ghostwriter_recorder::list_input_devices()
                .map_err(|e| format!("Failed to list audio devices: {}", e))?;

            // PulseAudio monitor sources record a speaker's output, not a microphone.
            Ok::<_, String>(with_default_entry(
                devices
                    .into_iter()
                    .filter(|d| !d.is_monitor)
                    .map(|d| AudioDevice {
                        index: d.id,
                        name: d.name,
                        is_default: false, // The explicit default is handled separately
                    }),
            ))
        })
        .await,
    )?
}

/// Saves and switches to a microphone. False when it couldn't be opened and the
/// one before it was saved again, which a notice has already told.
#[tauri::command]
#[specta::specta]
pub async fn set_selected_microphone(app: AppHandle, device_name: String) -> Result<bool, String> {
    let previous = update_settings(&app, |settings| {
        std::mem::replace(&mut settings.selected_microphone, to_choice(device_name))
    });

    // Switch the audio manager to the new device. change_microphone
    // can restart the cpal stream (blocking CoreAudio), run it on a blocking
    // thread, not inline on the webview/main run loop.
    let rm = app.state::<Arc<AudioRecordingManager>>().inner().clone();
    joined(tokio::task::spawn_blocking(move || rm.change_microphone(previous)).await)
}

#[tauri::command]
#[specta::specta]
pub fn get_selected_microphone(app: AppHandle) -> Result<String, String> {
    let settings = get_settings(&app);
    Ok(from_choice(settings.selected_microphone))
}

#[tauri::command]
#[specta::specta]
pub async fn get_available_output_devices() -> Result<Vec<AudioDevice>, String> {
    // cpal device enumeration can stall, run it off the webview/main run loop.
    joined(
        tokio::task::spawn_blocking(|| {
            let devices = list_output_devices()
                .map_err(|e| format!("Failed to list output devices: {}", e))?;

            Ok::<_, String>(with_default_entry(devices.into_iter().map(|d| {
                AudioDevice {
                    index: d.index,
                    name: d.name,
                    is_default: false, // The explicit default is handled separately
                }
            })))
        })
        .await,
    )?
}

#[tauri::command]
#[specta::specta]
pub fn set_selected_output_device(app: AppHandle, device_name: String) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.selected_output_device = to_choice(device_name)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_selected_output_device(app: AppHandle) -> Result<String, String> {
    let settings = get_settings(&app);
    Ok(from_choice(settings.selected_output_device))
}

#[tauri::command]
#[specta::specta]
pub async fn play_test_sound(app: AppHandle, sound_type: String) {
    let sound = match sound_type.as_str() {
        "start" => audio_feedback::SoundType::Start,
        "stop" => audio_feedback::SoundType::Stop,
        _ => {
            warn!("Unknown sound type: {}", sound_type);
            return;
        }
    };
    audio_feedback::play_test_sound(&app, sound);
}

#[tauri::command]
#[specta::specta]
pub fn set_clamshell_microphone(app: AppHandle, device_name: String) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.clamshell_microphone = to_choice(device_name)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_clamshell_microphone(app: AppHandle) -> Result<String, String> {
    let settings = get_settings(&app);
    Ok(from_choice(settings.clamshell_microphone))
}

#[tauri::command]
#[specta::specta]
pub fn is_recording(app: AppHandle) -> bool {
    let audio_manager = app.state::<Arc<AudioRecordingManager>>();
    audio_manager.is_recording()
}

/// Whether a dictation, an import or a retry is under way. An update waits for
/// it, since installing one restarts the app.
#[tauri::command]
#[specta::specta]
pub fn is_transcription_in_progress(app: AppHandle) -> bool {
    crate::restart_hold::is_starting() || transcribing(&app)
}

/// Holds new dictations and imports back so an update can restart the app;
/// false when one is under way. [`release_restart_hold`] ends it. Fails, holding
/// nothing back, when changed settings can't be saved: the restart would lose
/// them.
#[tauri::command]
#[specta::specta]
pub fn hold_for_restart(app: AppHandle) -> Result<bool, String> {
    if !crate::restart_hold::take(|| transcribing(&app)) {
        return Ok(false);
    }
    // The Windows installer ends the app without its usual goodbye.
    if let Err(e) = crate::settings::flush_settings() {
        crate::restart_hold::release();
        return Err(e);
    }
    Ok(true)
}

#[tauri::command]
#[specta::specta]
pub fn release_restart_hold() {
    crate::restart_hold::release();
}

fn transcribing(app: &AppHandle) -> bool {
    use crate::managers::transcription_jobs::TranscriptionJobManager;
    crate::tray::dictation_in_progress(app)
        || app
            .try_state::<Arc<TranscriptionJobManager>>()
            .is_some_and(|jobs| jobs.is_busy())
}

#[tauri::command]
#[specta::specta]
pub async fn get_microphone_channels(device_name: String) -> Result<u16, String> {
    // Device enumeration can stall, so keep it off the webview/main run loop.
    joined(
        tokio::task::spawn_blocking(move || {
            let devices = ghostwriter_recorder::list_input_devices()
                .map_err(|e| format!("Failed to list audio devices: {e}"))?;
            let device = if device_name.eq_ignore_ascii_case("default") {
                devices.into_iter().find(|device| device.is_default)
            } else {
                devices
                    .into_iter()
                    .find(|device| device.name == device_name)
            };
            // `channels` is unknown only on ALSA, where reading it opens the device.
            Ok(device.and_then(|device| device.channels).unwrap_or(1))
        })
        .await,
    )?
}

#[tauri::command]
#[specta::specta]
pub async fn set_selected_channel(app: AppHandle, channel: Option<u16>) -> Result<(), String> {
    // Restarting cpal can block, so keep it off the webview/main run loop. Apply
    // the runtime change before persisting it so a rejected active-recording
    // change does not become effective on the next launch.
    let manager = app.state::<Arc<AudioRecordingManager>>().inner().clone();
    joined(tokio::task::spawn_blocking(move || manager.update_selected_channel(channel)).await)?
        .map_err(|e| format!("Failed to update channel selection: {e}"))?;

    update_settings(&app, |settings| settings.selected_channel = channel);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn change_airpods_mode_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    // Same ordering as `set_selected_channel`: reopen off the main run loop,
    // persist only once the reopen succeeds.
    let manager = app.state::<Arc<AudioRecordingManager>>().inner().clone();
    joined(tokio::task::spawn_blocking(move || manager.update_airpods_mode(enabled)).await)?
        .map_err(|e| format!("Failed to update AirPods mode: {e}"))?;

    update_settings(&app, |settings| settings.airpods_mode = enabled);
    Ok(())
}
