//! When this computer last got a new version of Ghostwriter. Each launch
//! compares the running version with the one saved on disk and saves the time
//! when they differ, so the date is the update's (or the install's) and not
//! the release's.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

const FILE: &str = "installed_version.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Installed {
    version: String,
    /// Unix seconds of the first launch of `version`.
    since: i64,
}

fn read(path: &Path) -> Option<Installed> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Saves `version` with `now` unless it is the version already saved.
fn note(path: &Path, version: &str, now: i64) -> std::io::Result<()> {
    if read(path).is_some_and(|saved| saved.version == version) {
        return Ok(());
    }
    let text = serde_json::to_string(&Installed {
        version: version.to_string(),
        since: now,
    })?;
    std::fs::write(path, text)
}

/// Called once per launch.
pub fn note_running_version(app: &AppHandle) {
    let Ok(dir) = crate::portable::app_data_dir(app) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    if let Err(e) = note(&dir.join(FILE), env!("CARGO_PKG_VERSION"), now) {
        log::warn!("Could not save the update date: {e}");
    }
}

/// Unix seconds when this computer first ran the current version, or None
/// when that was never saved.
#[tauri::command]
#[specta::specta]
pub fn get_last_updated(app: AppHandle) -> Option<i64> {
    let dir = crate::portable::app_data_dir(&app).ok()?;
    read(&dir.join(FILE)).map(|saved| saved.since)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_moves_only_with_the_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let since = |path: &Path| read(path).map(|saved| saved.since);

        assert_eq!(since(&path), None);
        note(&path, "2.0.0", 100).unwrap();
        note(&path, "2.0.0", 200).unwrap();
        assert_eq!(since(&path), Some(100));
        note(&path, "2.0.1", 300).unwrap();
        assert_eq!(since(&path), Some(300));

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(since(&path), None);
        note(&path, "2.0.1", 400).unwrap();
        assert_eq!(since(&path), Some(400));
    }
}
