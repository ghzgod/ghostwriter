//! Which compute devices transcription may use, and how the accelerator
//! setting turns into an engine backend.

use anyhow::Result;
use log::{info, warn};
use serde::Serialize;
use specta::Type;
use transcribe_cpp::Backend;

use super::TranscriptionManager;
use crate::engine_supervisor::{DeviceInfo, EngineSupervisor};
use crate::settings::TranscribeAcceleratorSetting as Accelerator;

const MIB: u64 = 1024 * 1024;

#[derive(Serialize, Clone, Debug, Type)]
pub struct GpuDeviceOption {
    pub id: String,
    pub name: String,
    pub total_vram_mb: usize,
}

#[derive(Serialize, Clone, Debug, Type)]
pub struct AvailableAccelerators {
    pub transcribe: Vec<String>,
    pub gpu_devices: Vec<GpuDeviceOption>,
}

/// An x64 build emulated on an ARM64 Windows host cannot use the GPU.
pub(super) fn transcribe_gpu_disabled_for_host() -> bool {
    crate::utils::is_windows_x64_emulated_on_arm64()
}

/// The setting that actually applies on this host.
pub(super) fn effective_transcribe_accelerator(
    setting: Accelerator,
    gpu_disabled: bool,
) -> Accelerator {
    if gpu_disabled {
        Accelerator::Cpu
    } else {
        setting
    }
}

/// Map Ghostwriter's whisper accelerator setting to a transcribe-cpp [`Backend`].
///
/// `Auto` lets the library pick the best device (with CPU fallback), while
/// `Cpu` forces strict CPU. `Gpu` only remains as the companion setting for an
/// exact device; without a valid exact device it has the retired generic GPU
/// state's new Auto semantics. An emulated x64 process on Windows ARM64 forces
/// strict CPU for every setting.
pub(super) fn select_transcribe_backend(setting: Accelerator) -> Backend {
    select_transcribe_backend_for_host(setting, transcribe_gpu_disabled_for_host())
}

pub(super) fn select_transcribe_backend_for_host(
    setting: Accelerator,
    gpu_disabled: bool,
) -> Backend {
    match effective_transcribe_accelerator(setting, gpu_disabled) {
        Accelerator::Cpu => Backend::Cpu,
        Accelerator::Auto | Accelerator::Gpu => Backend::Auto,
    }
}

/// The device key a load should bind to: the user's persisted GPU choice,
/// only under the GPU setting. Registry indices and handles are
/// process-local, so settings store a key built from the backend's stable
/// `device_id` (or the name, for backends such as Metal that report none).
/// The worker falls back to automatic selection if that device is gone.
pub(super) fn resolve_gpu_device(setting: Accelerator, gpu_device: Option<&str>) -> Option<String> {
    if setting != Accelerator::Gpu || transcribe_gpu_disabled_for_host() {
        return None;
    }
    gpu_device.map(String::from)
}

/// The compute devices the latest worker listed. On a host without GPU
/// access every worker is CPU-only, so it lists no GPU.
fn listed_devices(engine: &EngineSupervisor) -> Result<Vec<DeviceInfo>> {
    engine
        .devices()
        .ok_or_else(|| anyhow::anyhow!("compute devices could not be listed (see the log for why)"))
}

pub(super) fn available_transcribe_accelerators(gpu_disabled: bool) -> Vec<String> {
    let names: &[&str] = if gpu_disabled {
        &["cpu"]
    } else {
        &["auto", "cpu", "gpu"]
    };
    names.iter().map(|name| name.to_string()).collect()
}

/// GPU devices as the latest worker listed them, so a GPU that comes back is
/// picked up. `id` is a persistent identity key, never the process-local
/// registry index; `total_vram_mb` is 0 when the backend reports no capacity.
/// Empty if listing failed.
fn gpu_device_options(engine: &EngineSupervisor) -> Vec<GpuDeviceOption> {
    let devices = listed_devices(engine).unwrap_or_default();
    devices
        .iter()
        .filter(|device| device.is_gpu())
        .map(|device| GpuDeviceOption {
            id: device.key.clone(),
            name: device.label().to_string(),
            total_vram_mb: (device.memory_total / MIB) as usize,
        })
        .collect()
}

/// Log the compute devices transcribe-cpp registers.
///
/// Devices are listed by a transcription worker process (see
/// [`crate::engine_supervisor`]), so GPU driver initialization never runs in
/// the app process. Listing opens the GPU, which on macOS loads ggml's Metal
/// library and compiles it when the system shader cache does not hold it yet
/// (the first launch after an install or update), so the app calls this from
/// a background thread instead of its startup path.
pub fn report_compute_devices(tm: &TranscriptionManager) {
    if transcribe_gpu_disabled_for_host() {
        warn!(
            "Windows x64 build is running under emulation on an ARM64 host; \
             disabling transcribe.cpp GPU acceleration and using CPU"
        );
    }
    match listed_devices(&tm.engine) {
        Err(e) => warn!("transcribe-cpp compute devices are unavailable: {}", e),
        Ok(devices) => {
            let names: Vec<String> = devices
                .iter()
                .map(|d| format!("{} ({})", d.name, d.kind))
                .collect();
            info!(
                "transcribe-cpp initialized with {} compute device(s): [{}]",
                devices.len(),
                names.join(", ")
            );
        }
    }
}

/// Human-readable list of the transcribe-cpp compute devices, for the
/// `--list-devices` flag. The reported `index` is the value to pass to
/// `--device-index`. Errors if the devices could not be listed.
pub fn describe_compute_devices(tm: &TranscriptionManager) -> Result<Vec<String>> {
    let lines = listed_devices(&tm.engine)?
        .iter()
        .map(|device| {
            let index = device
                .index
                .map_or_else(|| "-".to_string(), |i| i.to_string());
            format!(
                "index={} kind={} name={} vram={}MB",
                index,
                device.kind,
                device.label(),
                device.memory_total / MIB
            )
        })
        .collect();
    Ok(lines)
}

/// Return the accelerators available to this process on its current host.
pub fn get_available_accelerators(tm: &TranscriptionManager) -> AvailableAccelerators {
    AvailableAccelerators {
        transcribe: available_transcribe_accelerators(transcribe_gpu_disabled_for_host()),
        gpu_devices: gpu_device_options(&tm.engine),
    }
}
