use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone, Default)]
#[command(name = "ghostwriter", about = "Ghostwriter - Speech to Text")]
pub struct CliArgs {
    /// Start with the main window hidden
    #[arg(long)]
    pub start_hidden: bool,

    /// Disable the system tray icon (closing the window then quits, except on
    /// macOS, where the Dock icon stays)
    #[arg(long)]
    pub no_tray: bool,

    /// Toggle transcription on/off (sent to the running instance, or starts
    /// recording once Ghostwriter has launched)
    #[arg(long)]
    pub toggle_transcription: bool,

    /// Cancel the current operation (sent to the running instance; does
    /// nothing if Ghostwriter isn't running yet)
    #[arg(long)]
    pub cancel: bool,

    /// Enable debug mode with verbose logging
    #[arg(long)]
    pub debug: bool,

    /// Transcribe this WAV (16 kHz mono) headlessly and exit. Runs the same
    /// batch transcription path as the app, no mic, no silence removal, no
    /// download (the model must already be installed). Long audio is still
    /// chunked at pauses, as in the app.
    #[arg(short = 'f', long, value_name = "WAV")]
    pub transcribe_file: Option<PathBuf>,

    /// Model id to load for --transcribe-file (default: the selected model).
    #[arg(long)]
    pub model: Option<String>,

    /// Hard-select the compute device for --transcribe-file by its registry
    /// index (see --list-devices). Omit to use the persisted accelerator
    /// setting. transcribe-cpp (whisper-family) models only.
    #[arg(long, value_name = "N")]
    pub device_index: Option<usize>,

    /// List the transcribe-cpp compute devices (with indices) and exit.
    #[arg(long)]
    pub list_devices: bool,

    /// List the available models (with ids) and exit. Pass an id to --model.
    /// Honors --json for machine-readable output.
    #[arg(long)]
    pub list_models: bool,

    /// Repeat the transcription N times (best_ms reports the fastest run).
    #[arg(long, value_name = "N")]
    pub repeat: Option<usize>,

    /// Emit --transcribe-file results as JSON.
    #[arg(long)]
    pub json: bool,
}

/// Set once `--toggle-transcription` has been taken. A relaunch (update,
/// restart) repeats the arguments and inherits the environment.
const TOGGLE_TAKEN_ENV: &str = "GHOSTWRITER_TOGGLE_TAKEN";

impl CliArgs {
    /// Keeps `--toggle-transcription` only for the launch that was asked for.
    /// Call before any thread starts: it writes the environment.
    pub fn take_launch_toggle(&mut self) {
        let requested = self.toggle_transcription;
        self.toggle_transcription =
            launch_toggle(requested, std::env::var_os(TOGGLE_TAKEN_ENV).is_some());
        if requested {
            std::env::set_var(TOGGLE_TAKEN_ENV, "1");
        }
    }

    /// Whether this launch has nothing to do when no instance is running.
    pub fn is_cancel_only(&self) -> bool {
        self.cancel && !self.toggle_transcription
    }
}

fn launch_toggle(requested: bool, already_taken: bool) -> bool {
    requested && !already_taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relaunch_does_not_toggle_again() {
        assert!(launch_toggle(true, false));
        assert!(!launch_toggle(true, true));
        assert!(!launch_toggle(false, false));
    }

    #[test]
    fn cancel_alone_has_nothing_to_open_the_app_for() {
        let cancel = CliArgs {
            cancel: true,
            ..Default::default()
        };
        assert!(cancel.is_cancel_only());
        assert!(!CliArgs::default().is_cancel_only());
    }
}
