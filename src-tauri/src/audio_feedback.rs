use crate::audio_toolkit::audio::output_device_name;
use crate::audio_toolkit::FeedbackWindow;
use crate::settings::SoundTheme;
use crate::settings::{self, AppSettings};
use log::{debug, error, warn};
use rodio::cpal::traits::HostTrait;
use rodio::{DeviceSinkBuilder, MixerDeviceSink};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Manager};

mod pcm;

pub enum SoundType {
    Start,
    Stop,
}

fn resolve_sound_path(
    app: &AppHandle,
    settings: &AppSettings,
    sound_type: SoundType,
) -> Option<PathBuf> {
    let sound_file = get_sound_path(settings, sound_type);
    let base_dir = get_sound_base_dir(settings);
    match base_dir {
        tauri::path::BaseDirectory::AppData => {
            crate::portable::resolve_app_data(app, &sound_file).ok()
        }
        _ => app.path().resolve(&sound_file, base_dir).ok(),
    }
}

fn get_sound_path(settings: &AppSettings, sound_type: SoundType) -> String {
    match (settings.sound_theme, sound_type) {
        (SoundTheme::Custom, SoundType::Start) => "custom_start.wav".to_string(),
        (SoundTheme::Custom, SoundType::Stop) => "custom_stop.wav".to_string(),
        (_, SoundType::Start) => settings.sound_theme.to_start_path(),
        (_, SoundType::Stop) => settings.sound_theme.to_stop_path(),
    }
}

fn get_sound_base_dir(settings: &AppSettings) -> tauri::path::BaseDirectory {
    match settings.sound_theme {
        SoundTheme::Custom => tauri::path::BaseDirectory::AppData,
        _ => tauri::path::BaseDirectory::Resource,
    }
}

pub fn play_feedback_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_async(app, path);
    }
}

pub fn play_feedback_sound_blocking(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

pub fn play_test_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

/// Plays 16 kHz mono samples straight from memory through the same output
/// thread and device as the feedback sounds, then returns. Nothing is
/// written to disk and nothing is cached.
pub fn play_clip_blocking(app: &AppHandle, samples: Vec<f32>) -> Result<(), String> {
    let settings = settings::get_settings(app);
    let (reply, answer) = mpsc::channel();
    output_thread()
        .send(PlayRequest {
            path: PathBuf::new(),
            clip: Some(samples),
            selected_device: settings.selected_output_device.clone(),
            volume: settings.audio_feedback_volume.max(0.5),
            reply,
        })
        .map_err(|_| "sound output thread has stopped".to_string())?;
    let (player, _length) = answer
        .recv()
        .map_err(|_| "sound output thread has stopped".to_string())??;
    player.sleep_until_end();
    Ok(())
}

fn play_sound_async(app: &AppHandle, path: PathBuf) {
    let app_handle = app.clone();
    thread::spawn(move || {
        if let Err(e) = play_sound_at_path(&app_handle, path.as_path()) {
            error!("Failed to play sound '{}': {}", path.display(), e);
        }
    });
}

fn play_sound_blocking(app: &AppHandle, path: &Path) {
    if let Err(e) = play_sound_at_path(app, path) {
        error!("Failed to play sound '{}': {}", path.display(), e);
    }
}

fn play_sound_at_path(app: &AppHandle, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let settings = settings::get_settings(app);
    let volume = settings.audio_feedback_volume;
    let selected_device = settings.selected_output_device.clone();
    // The microphone hears this sound through the speakers; tell the capture
    // sink so it is not taken for speech.
    let window = app
        .try_state::<Arc<crate::managers::audio::AudioRecordingManager>>()
        .map(|rm| rm.feedback_window());
    play_audio_file(path, selected_device, volume, window)
}

fn play_audio_file(
    path: &Path,
    selected_device: Option<String>,
    volume: f32,
    window: Option<FeedbackWindow>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (reply, answer) = mpsc::channel();
    output_thread()
        .send(PlayRequest {
            path: path.to_path_buf(),
            clip: None,
            selected_device,
            volume,
            reply,
        })
        .map_err(|_| "sound output thread has stopped")?;
    let (player, length) = answer
        .recv()
        .map_err(|_| "sound output thread has stopped")??;
    if let Some(window) = window {
        window.mark(length);
    }
    player.sleep_until_end();
    Ok(())
}

/// How long the output stream stays open after the last sound ends. Short on
/// purpose: an open stream holds the speaker, and on macOS a second app using
/// it at the same time (a browser, a call) makes coreaudiod glitch, which is
/// heard as pops. A 120 s hold meant frequent dictation never let it go.
const IDLE_CLOSE: Duration = Duration::from_secs(1);

struct PlayRequest {
    path: PathBuf,
    /// A recording clip to play instead of the file at `path`; never cached
    /// and never written anywhere.
    clip: Option<Vec<f32>>,
    selected_device: Option<String>,
    volume: f32,
    reply: mpsc::Sender<Result<(rodio::Player, Duration), String>>,
}

/// The stream that is open, and the device it was opened on.
struct OpenOutput {
    device: Option<String>,
    sink: MixerDeviceSink,
    /// Decoded sounds at this stream's format, by file and modified time, so
    /// a changed theme or replaced custom file decodes again. A new stream
    /// starts empty because its sample rate or channels may differ.
    sounds: HashMap<PathBuf, (Option<SystemTime>, Arc<[rodio::Sample]>)>,
    /// Fade flag of the sound that was started last. Set when the next one
    /// starts, so the two never play over each other.
    last_fade: Option<Arc<AtomicBool>>,
}

/// Sounds play through one output stream that stays open between them.
/// Opening a fresh stream for every sound powers the output up each time,
/// which pops on some speakers, worst on the stop press while the model
/// starts decoding. The stream lives on its own thread, which owns it.
fn output_thread() -> &'static mpsc::Sender<PlayRequest> {
    static SENDER: OnceLock<mpsc::Sender<PlayRequest>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PlayRequest>();
        thread::spawn(move || {
            let mut open: Option<OpenOutput> = None;
            // When the last queued sound ends; the stream closes IDLE_CLOSE later.
            let mut sounding_until = Instant::now();
            loop {
                let request = if open.is_some() {
                    let wait =
                        sounding_until.saturating_duration_since(Instant::now()) + IDLE_CLOSE;
                    match rx.recv_timeout(wait) {
                        Ok(request) => request,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            open = None;
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                } else {
                    match rx.recv() {
                        Ok(request) => request,
                        Err(_) => return,
                    }
                };
                let started = start_sound(&mut open, &request).map_err(|e| e.to_string());
                if let Ok((_, length)) = &started {
                    sounding_until = sounding_until.max(Instant::now() + *length);
                }
                let _ = request.reply.send(started);
            }
        });
        tx
    })
}

/// Queues one sound on the open stream, reopening it when the output device
/// changed since it was opened. Volume is set before the sound starts.
fn start_sound(
    open: &mut Option<OpenOutput>,
    request: &PlayRequest,
) -> Result<(rodio::Player, Duration), Box<dyn std::error::Error>> {
    let device = output_device(request.selected_device.as_deref())?;
    let name = device.as_ref().and_then(output_device_name);
    if open.as_ref().is_none_or(|o| o.device != name) {
        *open = None;
        let builder = match device {
            Some(device) => DeviceSinkBuilder::from_device(device)?,
            None => DeviceSinkBuilder::from_default_device()?,
        };
        // rodio defaults to a fixed 2048-frame buffer, which some Bluetooth
        // outputs reject.
        let mut sink = builder
            .with_buffer_size(rodio::cpal::BufferSize::Default)
            .open_stream()?;
        sink.log_on_drop(false);
        *open = Some(OpenOutput {
            device: name,
            sink,
            sounds: HashMap::new(),
            last_fade: None,
        });
    }
    let Some(output) = open.as_mut() else {
        return Err("no output stream".into());
    };
    let config = output.sink.config();
    let (channels, rate) = (config.channel_count(), config.sample_rate());
    let modified = std::fs::metadata(&request.path)
        .and_then(|m| m.modified())
        .ok();
    let data = if let Some(clip) = &request.clip {
        pcm::clip_to_pcm(clip.clone(), channels, rate)
    } else {
        match output.sounds.get(&request.path) {
            Some((cached_at, data)) if *cached_at == modified => data.clone(),
            _ => {
                let data = pcm::decode_to_pcm(&request.path, channels, rate)?;
                output
                    .sounds
                    .insert(request.path.clone(), (modified, data.clone()));
                data
            }
        }
    };
    if let Some(previous) = output.last_fade.take() {
        previous.store(true, Ordering::Relaxed);
    }
    let fade = Arc::new(AtomicBool::new(false));
    output.last_fade = Some(fade.clone());
    let frames = data.len() / usize::from(channels.get());
    let length = Duration::from_secs_f64(frames as f64 / f64::from(rate.get()));
    let source = pcm::FeedbackSource::new(data, channels, rate, fade);
    let player = rodio::Player::connect_new(output.sink.mixer());
    player.set_volume(request.volume);
    player.append(source);
    Ok((player, length))
}

/// The device a sound should play on: the chosen one when it is connected,
/// otherwise the system default as it is right now.
fn output_device(
    selected: Option<&str>,
) -> Result<Option<rodio::cpal::Device>, Box<dyn std::error::Error>> {
    let host = crate::audio_toolkit::get_cpal_host();
    if let Some(name) = selected.filter(|name| *name != "Default") {
        if let Some(device) = host
            .output_devices()?
            .find(|device| output_device_name(device).as_deref() == Some(name))
        {
            return Ok(Some(device));
        }
        warn!("Device '{}' not found, using default device", name);
    }
    debug!("Using default device");
    Ok(host.default_output_device())
}
