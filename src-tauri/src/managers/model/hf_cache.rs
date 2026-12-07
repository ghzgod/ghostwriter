//! Lookup and removal of files in the Hugging Face cache layout
//! (`<root>/models--org--name/{refs,snapshots,blobs}`), across the active cache
//! and, for portable installs, the one an older release wrote to.

use hf_hub::Cache;
use log::{info, warn};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Cache roots in priority order: the active one first, then the pre-0.9.6
/// location portable installs may still hold models in. Only the active root
/// is ever written to by downloads.
pub(super) fn cache_roots() -> Vec<PathBuf> {
    let active = active_hf_cache_dir();
    let mut roots = vec![active.clone()];
    if crate::portable::is_portable() {
        let older = crate::portable::previous_hf_home()
            .map(|home| home.join("hub"))
            .unwrap_or_else(|| Cache::default().path().clone());
        if older != active {
            roots.push(older);
        }
    }
    roots
}

/// Where hf-hub writes new downloads.
pub(crate) fn active_hf_cache_dir() -> PathBuf {
    Cache::from_env().path().clone()
}

fn repo_folder(repo_id: &str) -> String {
    format!("models--{}", repo_id.replace('/', "--"))
}

/// The repo id a `models--org--name` folder holds, `None` for any other folder.
pub(super) fn repo_id_of_folder(folder: &str) -> Option<String> {
    folder
        .strip_prefix("models--")
        .map(|slug| slug.replace("--", "/"))
}

fn read_ref(repo_dir: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(repo_dir.join("refs").join(name)).ok()?;
    Some(text.trim().to_owned())
}

/// How well a snapshot folder matches the requested revision.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Standing {
    Requested,
    Head,
    Stray,
}

/// The snapshot folders of one cache root that exist, with their standing.
fn root_snapshots(root: &Path, repo_id: &str, revision: &str) -> Vec<(Standing, PathBuf)> {
    let repo_dir = root.join(repo_folder(repo_id));
    let snapshots = repo_dir.join("snapshots");
    let pinned = read_ref(&repo_dir, revision).unwrap_or_else(|| revision.to_owned());
    let head = read_ref(&repo_dir, "main");

    let listed = match fs::read_dir(&snapshots) {
        Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            warn!("Couldn't list HF snapshots at {:?}: {}", snapshots, e);
            Vec::new()
        }
    };
    // Named refs resolve even where listing the directory fails.
    let named = [Some(pinned.as_str()), Some(revision), head.as_deref()]
        .into_iter()
        .flatten()
        .map(|commit| snapshots.join(commit));

    named
        .chain(listed)
        .filter(|dir| dir.is_dir())
        .filter_map(|dir| {
            let commit = dir.file_name()?.to_str()?;
            let standing = if commit == revision || commit == pinned {
                Standing::Requested
            } else if head.as_deref() == Some(commit) {
                Standing::Head
            } else {
                Standing::Stray
            };
            Some((standing, dir))
        })
        .collect()
}

/// Snapshot folders of a repo that could hold the file, best first: the one
/// the requested revision resolves to, then whatever `main` points at, then
/// every other snapshot; ties go to the earlier cache root.
pub(super) fn snapshot_dirs(roots: &[PathBuf], repo_id: &str, revision: &str) -> Vec<PathBuf> {
    let mut found: Vec<(Standing, usize, PathBuf)> = roots
        .iter()
        .enumerate()
        .flat_map(|(slot, root)| {
            root_snapshots(root, repo_id, revision)
                .into_iter()
                .map(move |(standing, dir)| (standing, slot, dir))
        })
        .collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, _, dir)| dir).collect()
}

/// Every cached copy of `filename`, dangling symlinks included, best first.
pub(super) fn pointers(
    roots: &[PathBuf],
    repo_id: &str,
    revision: &str,
    filename: &str,
) -> Vec<PathBuf> {
    snapshot_dirs(roots, repo_id, revision)
        .into_iter()
        .map(|dir| dir.join(filename))
        .filter(|p| p.is_file() || p.is_symlink())
        .collect()
}

/// The best copy of `filename` that actually exists, whichever revision
/// downloaded it.
pub(super) fn find(
    roots: &[PathBuf],
    repo_id: &str,
    revision: &str,
    filename: &str,
) -> Option<PathBuf> {
    pointers(roots, repo_id, revision, filename)
        .into_iter()
        .find(|p| p.is_file())
}

/// The sha256 an HF cache pointer names, read from the blob it links to (LFS
/// blobs are stored under their sha256). `None` when the file is not such a
/// link, so the caller falls back to the size.
pub(super) fn blob_sha256(pointer: &Path) -> Option<String> {
    let blob = fs::canonicalize(pointer).ok()?;
    let name = blob.file_name()?.to_str()?;
    (name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| name.to_ascii_lowercase())
}

/// Whether the file at `path` is the catalog's file called `filename`.
pub(super) fn is_catalog_file(path: &Path, filename: &str) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    crate::catalog::file_matching(filename, meta.len(), blob_sha256(path).as_deref()).is_some()
}

/// Every cached copy of the catalog file `filename` under any repo owner: the
/// same bytes as the catalog's, in whichever repo folder holds them.
fn equivalents(roots: &[PathBuf], filename: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        let Ok(listing) = fs::read_dir(root) else {
            continue;
        };
        for folder in listing.flatten() {
            let folder = folder.file_name().to_string_lossy().into_owned();
            let Some(repo_id) = repo_id_of_folder(&folder) else {
                continue;
            };
            let here = [root.clone()];
            found.extend(
                snapshot_dirs(&here, &repo_id, "main")
                    .into_iter()
                    .map(|dir| dir.join(filename))
                    .filter(|p| p.is_file() && is_catalog_file(p, filename)),
            );
        }
    }
    found
}

/// The first such copy.
pub(super) fn find_equivalent(roots: &[PathBuf], filename: &str) -> Option<PathBuf> {
    equivalents(roots, filename).into_iter().next()
}

/// Whether a repo folder holds no model file any more (refs and empty
/// folders do not count).
fn repo_is_empty(repo_dir: &Path) -> bool {
    let mut pending = vec![repo_dir.join("snapshots"), repo_dir.join("blobs")];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                _ => return false,
            }
        }
    }
    true
}

/// Delete the copies of catalog file `filename` held under other repos: each
/// pointer with the blob only it uses, then the repo folder itself once it
/// holds nothing else. Returns whether anything was removed.
pub(super) fn purge_equivalents(roots: &[PathBuf], filename: &str) -> io::Result<bool> {
    let targets = equivalents(roots, filename);
    let doomed: HashSet<PathBuf> = targets.iter().cloned().collect();
    let mut removed = false;
    for pointer in &targets {
        let repo_dir = repo_dir_of(pointer);
        match owned_blob(pointer, &doomed) {
            Ok(Some(blob)) => {
                info!("Deleting HF cache blob at: {:?}", blob);
                removed |= remove_quietly(&blob)?;
            }
            Ok(None) => {}
            Err(e) => warn!("Keeping HF cache blob for {:?}: {}", pointer, e),
        }
        info!("Deleting HF cache file at: {:?}", pointer);
        removed |= remove_quietly(pointer)?;
        if let Some(dir) = repo_dir.filter(|d| repo_is_empty(d)) {
            info!("Removing empty HF cache folder: {:?}", dir);
            fs::remove_dir_all(&dir)?;
        }
    }
    Ok(removed)
}

/// The `models--org--name` folder a cached path lives under.
pub(super) fn repo_dir_of(cached: &Path) -> Option<PathBuf> {
    cached
        .ancestors()
        .find(|dir| {
            dir.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| repo_id_of_folder(name).is_some())
        })
        .map(Path::to_path_buf)
}

/// Whether any symlink under `snapshots` other than the ones being deleted
/// resolves to `blob`. Errors while listing are surfaced, not guessed around.
fn referenced_elsewhere(
    snapshots: &Path,
    blob: &Path,
    deleting: &HashSet<PathBuf>,
) -> io::Result<bool> {
    let mut pending = vec![snapshots.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if deleting.contains(&path) {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_symlink() {
                match fs::canonicalize(&path) {
                    Ok(target) if target == blob => return Ok(true),
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(false)
}

/// The blob behind a snapshot pointer, if deleting the pointer should delete
/// it too. Plain files, dangling links, links that leave the repo's `blobs/`
/// directory and blobs another name still points at all yield `None`.
fn owned_blob(pointer: &Path, deleting: &HashSet<PathBuf>) -> io::Result<Option<PathBuf>> {
    let is_link = fs::symlink_metadata(pointer).is_ok_and(|m| m.file_type().is_symlink());
    let repo_dir = match repo_dir_of(pointer) {
        Some(dir) if is_link => dir,
        _ => return Ok(None),
    };
    let blob = match fs::canonicalize(pointer) {
        Ok(blob) => blob,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let blobs = fs::canonicalize(repo_dir.join("blobs"))?;
    if blob.parent() != Some(blobs.as_path()) {
        return Ok(None);
    }
    let shared = referenced_elsewhere(&repo_dir.join("snapshots"), &blob, deleting)?;
    Ok((!shared).then_some(blob))
}

/// `remove_file` where "already gone" is `Ok(false)`; other failures name the file.
fn remove_quietly(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("couldn't remove {}: {}", path.display(), e),
        )),
    }
}

/// Delete every cached copy of `filename` together with the blobs only those
/// copies use; the repo's other files, refs and empty folders stay. Returns
/// whether anything was removed. A blob goes before its pointer so that a
/// failure leaves the model reading as still downloaded.
pub(super) fn purge(
    roots: &[PathBuf],
    repo_id: &str,
    revision: &str,
    filename: &str,
) -> io::Result<bool> {
    let targets = pointers(roots, repo_id, revision, filename);
    let doomed: HashSet<PathBuf> = targets.iter().cloned().collect();
    let mut removed = false;
    for pointer in &targets {
        match owned_blob(pointer, &doomed) {
            Ok(Some(blob)) => {
                info!("Deleting HF cache blob at: {:?}", blob);
                removed |= remove_quietly(&blob)?;
            }
            Ok(None) => {}
            // Unable to tell whether the blob is shared: leave it, at worst
            // its space stays used.
            Err(e) => warn!("Keeping HF cache blob for {:?}: {}", pointer, e),
        }
        info!("Deleting HF cache file at: {:?}", pointer);
        removed |= remove_quietly(pointer)?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn snapshot_file(root: &Path, repo: &str, commit: &str, name: &str) -> PathBuf {
        let path = root
            .join(repo_folder(repo))
            .join("snapshots")
            .join(commit)
            .join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"weights").unwrap();
        path
    }

    #[test]
    fn repo_id_of_folder_reverses_repo_folder() {
        assert_eq!(
            repo_id_of_folder("models--org--name"),
            Some("org/name".to_string())
        );
        assert_eq!(repo_id_of_folder("datasets--org--name"), None);
    }

    #[test]
    fn repo_folder_swaps_the_slash() {
        assert_eq!(repo_folder("org/name"), "models--org--name");
    }

    #[test]
    fn the_repo_dir_is_found_from_any_depth_below_it() {
        let deep = Path::new("/c/models--a--b/snapshots/abc/sub/f.gguf");
        assert_eq!(repo_dir_of(deep), Some(PathBuf::from("/c/models--a--b")));
        assert_eq!(repo_dir_of(Path::new("/c/other/f.gguf")), None);
    }

    #[test]
    fn earlier_roots_win_between_equal_snapshots() {
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        let a = snapshot_file(first.path(), "o/m", "c1", "f.gguf");
        let b = snapshot_file(second.path(), "o/m", "c1", "f.gguf");
        let roots = [first.path().to_path_buf(), second.path().to_path_buf()];
        assert_eq!(pointers(&roots, "o/m", "c1", "f.gguf"), [a, b]);
    }

    #[test]
    fn removing_a_missing_file_is_not_an_error() {
        let dir = TempDir::new().unwrap();
        assert!(!remove_quietly(&dir.path().join("nope")).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_blob_is_deleted_only_when_nothing_else_points_at_it() {
        let root = TempDir::new().unwrap();
        let repo = root.path().join(repo_folder("o/m"));
        let blobs = repo.join("blobs");
        fs::create_dir_all(&blobs).unwrap();
        fs::write(blobs.join("h"), b"x").unwrap();
        let link = |commit: &str, name: &str| {
            let dir = repo.join("snapshots").join(commit);
            fs::create_dir_all(&dir).unwrap();
            std::os::unix::fs::symlink(blobs.join("h"), dir.join(name)).unwrap();
        };
        link("c1", "a.gguf");
        link("c1", "b.gguf");
        let roots = [root.path().to_path_buf()];

        assert!(purge(&roots, "o/m", "c1", "a.gguf").unwrap());
        assert!(blobs.join("h").exists());
        assert!(purge(&roots, "o/m", "c1", "b.gguf").unwrap());
        assert!(!blobs.join("h").exists());
    }
}
