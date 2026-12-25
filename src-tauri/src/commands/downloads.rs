//! How many times Ghostwriter has been downloaded, from GitHub's public release
//! stats. Only installer files count, not update signatures or the feed, so
//! the number is close to new installs (Windows and Linux updates download the
//! installer too, so they are included). Asked at most once a day, kept on
//! disk for offline starts, and never asked while update checks are off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::settings::{get_settings, update_checks_effectively_enabled};

const RELEASES_URL: &str = "https://api.github.com/repos/ghzgod/ghostwriter/releases";
const PER_PAGE: usize = 100;
/// More pages than the repo will have for years; a bound in case of a loop.
const MAX_PAGES: u32 = 20;
const REFRESH_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const CACHE_FILE: &str = "download_count.json";
const INSTALLER_SUFFIXES: [&str; 6] = [".dmg", ".exe", ".msi", ".appimage", ".deb", ".rpm"];

static REFRESHING: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
struct Cached {
    count: u64,
    /// Unix seconds.
    fetched_at: u64,
}

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    download_count: u64,
}

fn is_installer(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    INSTALLER_SUFFIXES.iter().any(|s| name.ends_with(s))
}

fn installer_downloads(releases: &[Release]) -> u64 {
    releases
        .iter()
        .flat_map(|r| &r.assets)
        .filter(|a| is_installer(&a.name))
        .map(|a| a.download_count)
        .sum()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    crate::portable::app_data_dir(app)
        .ok()
        .map(|d| d.join(CACHE_FILE))
}

fn read_cache(app: &AppHandle) -> Option<Cached> {
    let text = std::fs::read_to_string(cache_path(app)?).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_cache(app: &AppHandle, cached: Cached) {
    let Some(path) = cache_path(app) else { return };
    if let Ok(text) = serde_json::to_string(&cached) {
        if let Err(e) = std::fs::write(&path, text) {
            log::debug!("Could not save the download count: {e}");
        }
    }
}

async fn fetch_count() -> Result<u64, String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        // GitHub's API refuses requests without a User-Agent.
        .user_agent("Ghostwriter")
        .build()
        .map_err(|e| e.to_string())?;
    let mut releases = Vec::new();
    for page in 1..=MAX_PAGES {
        let batch: Vec<Release> = client
            .get(RELEASES_URL)
            .query(&[
                ("per_page", PER_PAGE.to_string()),
                ("page", page.to_string()),
            ])
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let last = batch.len() < PER_PAGE;
        releases.extend(batch);
        if last {
            break;
        }
    }
    Ok(installer_downloads(&releases))
}

/// Asks GitHub and saves the answer. One request at a time.
async fn refresh(app: &AppHandle) -> Option<u64> {
    if REFRESHING.swap(true, Ordering::SeqCst) {
        return None;
    }
    let result = fetch_count().await;
    REFRESHING.store(false, Ordering::SeqCst);
    match result {
        Ok(count) => {
            write_cache(
                app,
                Cached {
                    count,
                    fetched_at: now_secs(),
                },
            );
            Some(count)
        }
        Err(e) => {
            log::debug!("Could not read the download count: {e}");
            None
        }
    }
}

/// Ghostwriter's installer downloads across every release, or None when it
/// has never been read. A saved count older than a day is returned at once
/// and refreshed in the background.
#[tauri::command]
#[specta::specta]
pub async fn get_download_count(app: AppHandle) -> Option<u64> {
    let cached = read_cache(&app);
    if !update_checks_effectively_enabled(&get_settings(&app)) {
        return cached.map(|c| c.count);
    }
    match cached {
        Some(c) if now_secs().saturating_sub(c.fetched_at) < REFRESH_AFTER.as_secs() => {
            Some(c.count)
        }
        Some(c) => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                refresh(&app).await;
            });
            Some(c.count)
        }
        None => refresh(&app).await,
    }
}

/// Reads the count at launch when it is due, so Home has it on first open.
pub fn warm(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        get_download_count(app).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, download_count: u64) -> Asset {
        Asset {
            name: name.to_string(),
            download_count,
        }
    }

    #[test]
    fn counts_installers_only() {
        let releases = vec![
            Release {
                assets: vec![
                    asset("Ghostwriter_2.0.0_aarch64.dmg", 10),
                    asset("Ghostwriter_2.0.0_aarch64.app.tar.gz", 4),
                    asset("Ghostwriter_2.0.0_aarch64.app.tar.gz.sig", 4),
                    asset("latest.json", 50),
                    asset("Ghostwriter_2.0.0_x64-setup.exe", 3),
                    asset("Ghostwriter_2.0.0_x64-setup.exe.sig", 2),
                ],
            },
            Release {
                assets: vec![
                    asset("Ghostwriter_2.0.0_amd64.AppImage", 5),
                    asset("Ghostwriter_2.0.0_amd64.deb", 1),
                    asset("Ghostwriter-2.0.0-1.x86_64.rpm", 1),
                    asset("Ghostwriter_2.0.0_x64_en-US.msi", 2),
                ],
            },
        ];
        assert_eq!(installer_downloads(&releases), 22);
    }

    /// Parses a saved copy of GitHub's real answer. Run with
    /// `GW_RELEASES_JSON=<file> cargo test --lib -- --ignored real_answer`.
    #[test]
    #[ignore = "needs a saved GitHub answer"]
    fn real_answer() {
        let path = std::env::var("GW_RELEASES_JSON").expect("GW_RELEASES_JSON");
        let releases: Vec<Release> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        println!("installer downloads: {}", installer_downloads(&releases));
    }

    #[test]
    fn cache_round_trips() {
        let cached = Cached {
            count: 88,
            fetched_at: 1_700_000_000,
        };
        let text = serde_json::to_string(&cached).unwrap();
        assert_eq!(serde_json::from_str::<Cached>(&text).unwrap(), cached);
    }
}
