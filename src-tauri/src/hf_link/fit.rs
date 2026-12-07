//! Whether this computer can run a model and has room for it: total memory,
//! free disk space, and the math that turns them into a verdict.

use serde::{Deserialize, Serialize};
use specta::Type;
use std::path::Path;

const MIB: u64 = 1024 * 1024;

/// How a model's memory need compares with this computer's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Fits,
    /// Needs more than 70% of memory: it runs, the computer slows down.
    Tight,
    /// Needs more than 90% of memory.
    TooBig,
    /// Memory could not be read.
    Unknown,
}

/// Which kind of model the estimate is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Speech,
    Cleanup,
}

/// Memory the model needs once loaded: the file plus working buffers.
pub fn memory_needed(load: Load, file_bytes: u64) -> u64 {
    match load {
        // file * 1.2 + 300 MB
        Load::Speech => file_bytes / 10 * 12 + 300 * MIB,
        // file * 1.3 + room for the 4096-token context
        Load::Cleanup => file_bytes / 10 * 13 + 256 * MIB,
    }
}

pub fn judge_fit(needed: u64, total_memory: u64) -> Fit {
    if total_memory == 0 {
        return Fit::Unknown;
    }
    // Integer percent of memory, rounded down.
    let used_pct = (u128::from(needed) * 100) / u128::from(total_memory);
    if used_pct > 90 {
        Fit::TooBig
    } else if used_pct > 70 {
        Fit::Tight
    } else {
        Fit::Fits
    }
}

/// Disk space a download needs: the file plus a 10% margin.
pub fn disk_needed(file_bytes: u64) -> u64 {
    file_bytes + file_bytes / 10
}

pub fn disk_enough(file_bytes: u64, free_bytes: u64) -> bool {
    free_bytes >= disk_needed(file_bytes)
}

/// Total physical memory in bytes, 0 when unknown. On Apple silicon this is
/// the unified memory the GPU shares; elsewhere there is no VRAM figure, so
/// system memory is the measure.
pub fn total_memory() -> u64 {
    platform::total_memory()
}

/// Free space on the volume holding `path` (or its nearest existing parent),
/// 0 when unknown.
pub fn free_disk_space(path: &Path) -> u64 {
    let mut probe = path;
    while !probe.exists() {
        match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => probe = parent,
            _ => break,
        }
    }
    #[cfg(unix)]
    {
        statvfs_free(probe)
    }
    #[cfg(windows)]
    {
        platform::free_disk_space(probe)
    }
}

#[cfg(unix)]
fn statvfs_free(path: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return 0;
    };
    // SAFETY: `c_path` is NUL-terminated and `stat` is a valid out pointer.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stat) != 0 {
            return 0;
        }
        (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    pub fn total_memory() -> u64 {
        let mut value: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: `value` and `len` are valid for the call and `len` matches
        // the size of `value`.
        let rc = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut value as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc == 0 {
            value
        } else {
            0
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    pub fn total_memory() -> u64 {
        // SAFETY: sysconf has no preconditions.
        let (pages, page) = unsafe {
            (
                libc::sysconf(libc::_SC_PHYS_PAGES),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        if pages > 0 && page > 0 {
            pages as u64 * page as u64
        } else {
            0
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    pub fn total_memory() -> u64 {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `status` is initialised with its size as the API requires.
        match unsafe { GlobalMemoryStatusEx(&mut status) } {
            Ok(()) => status.ullTotalPhys,
            Err(_) => 0,
        }
    }

    pub fn free_disk_space(path: &Path) -> u64 {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut available: u64 = 0;
        // SAFETY: `wide` is NUL-terminated and `available` is a valid out pointer.
        match unsafe {
            GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None)
        } {
            Ok(()) => available,
            Err(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * MIB;

    #[test]
    fn memory_estimates() {
        assert_eq!(memory_needed(Load::Speech, 0), 300 * MIB);
        assert_eq!(memory_needed(Load::Speech, 1000), 1200 + 300 * MIB);
        assert_eq!(memory_needed(Load::Cleanup, 1000), 1300 + 256 * MIB);
    }

    #[test]
    fn fit_thresholds() {
        let ram = 16 * GIB;
        assert_eq!(judge_fit(ram / 2, ram), Fit::Fits);
        assert_eq!(judge_fit(ram * 70 / 100, ram), Fit::Fits);
        assert_eq!(judge_fit(ram * 72 / 100, ram), Fit::Tight);
        assert_eq!(judge_fit(ram * 90 / 100, ram), Fit::Tight);
        assert_eq!(judge_fit(ram * 92 / 100, ram), Fit::TooBig);
        assert_eq!(judge_fit(ram * 2, ram), Fit::TooBig);
        assert_eq!(judge_fit(1, 0), Fit::Unknown);
    }

    #[test]
    fn disk_margin() {
        assert_eq!(disk_needed(1000), 1100);
        assert!(disk_enough(1000, 1100));
        assert!(!disk_enough(1000, 1099));
        assert!(disk_enough(0, 0));
    }

    #[test]
    #[cfg(unix)]
    fn this_machine_reports_memory_and_disk() {
        assert!(total_memory() > 0);
        assert!(free_disk_space(&std::env::temp_dir().join("not-yet-created")) > 0);
    }
}
