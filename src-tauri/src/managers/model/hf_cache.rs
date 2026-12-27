//! Lookup and removal of files in the Hugging Face cache layout
//! (`<root>/models--org--name/{refs,snapshots,blobs}`), across the active cache
//! and, for portable installs, the one an older release wrote to.

use super::ModelSource;
use hf_hub::Cache;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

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
    let commit = text.trim();
    // A path here would lead to another repo's files, which deleting this
    // one's would take.
    let plain = commit != "." && commit != ".." && !commit.contains(['/', '\\', ':']);
    (plain && !commit.is_empty()).then(|| commit.to_owned())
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
        .filter(|dir| dir.is_dir() && !dir.is_symlink())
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

/// Where `filename` sits in the snapshot folder `dir`, or `None` when the way
/// there leaves it: through a linked folder or a `..`. The file itself is
/// normally a link, to its blob.
fn inside(dir: &Path, filename: &str) -> Option<PathBuf> {
    let mut path = dir.to_path_buf();
    let mut parts = Path::new(filename).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return None;
        };
        path.push(name);
        if parts.peek().is_some() && path.is_symlink() {
            return None;
        }
    }
    Some(path)
}

/// Whether no folder between a cache root and `path` is a link, so that deleting
/// `path` cannot reach another repo's files or leave the cache.
fn is_own(roots: &[PathBuf], path: &Path) -> bool {
    roots.iter().any(|root| {
        let Some(folders) = path.strip_prefix(root).ok().and_then(Path::parent) else {
            return false;
        };
        let mut dir = root.clone();
        folders.components().all(|part| {
            dir.push(part);
            matches!(part, Component::Normal(_)) && dir.is_dir() && !dir.is_symlink()
        })
    })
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
        .filter_map(|dir| inside(&dir, filename))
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

/// Whether the file at `path` is the one of `size` bytes and digest `sha256`,
/// read in full when its name in the cache doesn't tell.
pub(super) fn holds(path: &Path, size: u64, sha256: Option<&str>) -> bool {
    if path.metadata().map_or(true, |meta| meta.len() != size) {
        return false;
    }
    sha256.is_none_or(|wanted| {
        blob_sha256(path)
            .or_else(|| crate::utils::file_sha256(path).ok())
            .is_some_and(|found| found.eq_ignore_ascii_case(wanted))
    })
}

/// Whether both files hold the same, read in full when their names in the cache
/// don't tell.
pub(super) fn same_content(a: &Path, b: &Path) -> bool {
    if fs::canonicalize(a).ok() == fs::canonicalize(b).ok() {
        return true;
    }
    let digest = |path: &Path| blob_sha256(path).or_else(|| crate::utils::file_sha256(path).ok());
    let size = |path: &Path| path.metadata().map(|meta| meta.len()).ok();
    size(a) == size(b) && digest(a).is_some_and(|found| digest(b) == Some(found))
}

/// Whether the file at `path` is the catalog's file called `filename`.
pub(super) fn is_catalog_file(path: &Path, filename: &str) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    crate::catalog::file_matching(filename, meta.len(), blob_sha256(path).as_deref()).is_some()
}

/// [`is_catalog_file`] for a file nobody put in the models folder: one of the
/// same name and size from another repo has to have the catalog's content too.
///
/// A plain copy in the snapshot the catalog pins was checked as it was
/// downloaded, so it isn't read through again: where links can't be made, every
/// model is one.
pub(super) fn has_catalog_content(path: &Path, filename: &str) -> bool {
    is_catalog_file(path, filename)
        && (in_pinned_snapshot(path, filename) || content_matches(path, filename))
}

fn in_pinned_snapshot(path: &Path, filename: &str) -> bool {
    let Some(ModelSource::HuggingFace { revision, .. }) =
        crate::catalog::file_in_catalog(filename, None).map(|(desc, _)| &desc.source)
    else {
        return false;
    };
    blob_sha256(path).is_none()
        && path.ancestors().any(|dir| {
            dir.file_name() == Some(OsStr::new(revision))
                && dir.parent().and_then(Path::file_name) == Some(OsStr::new("snapshots"))
        })
}

fn content_matches(path: &Path, filename: &str) -> bool {
    content_sha256(path)
        .is_some_and(|found| crate::catalog::file_matching(filename, 0, Some(&found)).is_some())
}

/// A file's sha256: the blob name it links to, else hashed once and remembered
/// for as long as its size and time stay the same.
fn content_sha256(path: &Path) -> Option<String> {
    type Seen = HashMap<(PathBuf, u64, Option<SystemTime>), String>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Mutex::default);
    if let Some(named) = blob_sha256(path) {
        return Some(named);
    }
    let meta = path.metadata().ok()?;
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    if let Some(known) = SEEN.lock().ok()?.get(&key) {
        return Some(known.clone());
    }
    let digest = crate::utils::file_sha256(path).ok()?;
    SEEN.lock().ok()?.insert(key, digest.clone());
    Some(digest)
}

/// Every cached copy of `filename` under any repo owner whose content is the
/// catalog entry's: a name alone never matches.
fn equivalents(roots: &[PathBuf], filename: &str, sha256: &str, size: u64) -> Vec<PathBuf> {
    let same = |path: &Path| {
        // A file that names no blob is only hashed when its size fits.
        (blob_sha256(path).is_some() || path.metadata().is_ok_and(|m| m.len() == size))
            && content_sha256(path).is_some_and(|found| found.eq_ignore_ascii_case(sha256))
    };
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
                    .filter_map(|dir| inside(&dir, filename))
                    .filter(|p| p.is_file() && same(p)),
            );
        }
    }
    found
}

/// The first such copy.
pub(super) fn find_equivalent(
    roots: &[PathBuf],
    filename: &str,
    sha256: &str,
    size: u64,
) -> Option<PathBuf> {
    equivalents(roots, filename, sha256, size)
        .into_iter()
        .next()
}

/// Whether a repo folder holds no model file any more (refs and empty
/// folders do not count). Anything the cache doesn't make itself, or that can't
/// be read, counts as something to keep.
fn repo_is_empty(repo_dir: &Path) -> bool {
    let Ok(top) = fs::read_dir(repo_dir) else {
        return false;
    };
    let mut pending = Vec::new();
    for entry in top {
        let Ok(entry) = entry else { return false };
        match entry.file_name().to_str() {
            Some("snapshots" | "blobs") => pending.push(entry.path()),
            Some("refs" | ".no_exist" | ".DS_Store") => {}
            _ => return false,
        }
    }
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            return false;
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

/// Delete the verified copies of catalog file `filename` held under other repos: each
/// pointer with the blob only it uses, then the repo folder itself once it
/// holds nothing else. Returns whether anything was removed.
pub(super) fn purge_equivalents(
    roots: &[PathBuf],
    filename: &str,
    sha256: &str,
    size: u64,
) -> io::Result<bool> {
    let mut targets = equivalents(roots, filename, sha256, size);
    targets.retain(|p| is_own(roots, p));
    let doomed: HashSet<PathBuf> = targets.iter().cloned().collect();
    let mut removed = false;
    for pointer in &targets {
        let repo_dir = repo_dir_of(pointer);
        match owned_blob(roots, pointer, &doomed) {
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

/// Whether any symlink in any repo of the cache, other than the ones being
/// deleted, resolves to `blob`: repos can share a file through a linked folder.
/// Errors while listing are surfaced, not guessed around.
fn referenced_elsewhere(
    roots: &[PathBuf],
    blob: &Path,
    deleting: &HashSet<PathBuf>,
) -> io::Result<bool> {
    // One file can be reached by two paths, so each is known by its real folder.
    let place = |path: &Path| {
        Some(
            fs::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        )
    };
    let deleting: HashSet<PathBuf> = deleting.iter().filter_map(|p| place(p)).collect();
    let mut pending = Vec::new();
    for root in roots {
        for repo in list(root)? {
            pending.push(repo?.path().join("snapshots"));
        }
    }
    let mut visited = HashSet::new();
    while let Some(dir) = pending.pop() {
        let real = match fs::canonicalize(&dir) {
            Ok(real) => real,
            Err(e) if is_absent(&e) => continue,
            Err(e) => return Err(e),
        };
        if !real.is_dir() || !visited.insert(real.clone()) {
            continue;
        }
        for entry in list(&real)? {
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
                    Ok(target) if target.is_dir() => pending.push(target),
                    Ok(_) => {}
                    Err(e) if is_absent(&e) => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(false)
}

/// Whether nothing is there: a cache root also holds plain files.
fn is_absent(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The entries of `dir`, none when it does not exist.
fn list(dir: &Path) -> io::Result<Vec<io::Result<fs::DirEntry>>> {
    match fs::read_dir(dir) {
        Ok(entries) => Ok(entries.collect()),
        Err(e) if is_absent(&e) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The blob behind a snapshot pointer, if deleting the pointer should delete
/// it too. Plain files, dangling links, links that leave the repo's `blobs/`
/// directory and blobs another name still points at all yield `None`.
fn owned_blob(
    roots: &[PathBuf],
    pointer: &Path,
    deleting: &HashSet<PathBuf>,
) -> io::Result<Option<PathBuf>> {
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
    // A `blobs` folder linked elsewhere keeps its files: they can be another
    // repo's, whose names are not looked at here.
    let own = fs::canonicalize(&repo_dir)?.join("blobs");
    if blob.parent() != Some(blobs.as_path()) || blobs != own {
        return Ok(None);
    }
    let shared = referenced_elsewhere(roots, &blob, deleting)?;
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

/// Delete the cached files `copies` together with the blobs only those copies
/// use; the repo's other files, refs and empty folders stay. Returns
/// whether anything was removed. A blob goes before its pointer so that a
/// failure leaves the model reading as still downloaded.
pub(super) fn purge(roots: &[PathBuf], copies: &[PathBuf]) -> io::Result<bool> {
    let mut targets = copies.to_vec();
    targets.retain(|p| is_own(roots, p));
    let doomed: HashSet<PathBuf> = targets.iter().cloned().collect();
    let mut removed = false;
    for pointer in &targets {
        match owned_blob(roots, pointer, &doomed) {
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

    fn purge(roots: &[PathBuf], repo: &str, rev: &str, file: &str) -> io::Result<bool> {
        super::purge(roots, &pointers(roots, repo, rev, file))
    }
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
    fn a_repo_folder_with_anything_foreign_in_it_is_not_empty() {
        let root = TempDir::new().unwrap();
        let repo = root.path().join(repo_folder("o/m"));
        assert!(!repo_is_empty(&repo), "it can't be read");
        fs::create_dir_all(repo.join("snapshots/c1")).unwrap();
        fs::create_dir_all(repo.join("refs")).unwrap();
        fs::write(repo.join("refs/main"), b"c1").unwrap();
        assert!(repo_is_empty(&repo));
        fs::write(repo.join("notes.txt"), b"mine").unwrap();
        assert!(!repo_is_empty(&repo));
        fs::remove_file(repo.join("notes.txt")).unwrap();
        snapshot_file(root.path(), "o/m", "c1", "f.gguf");
        assert!(!repo_is_empty(&repo));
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

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_in_a_snapshot_is_never_followed() {
        let (cache, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let roots = [cache.path().to_path_buf()];
        let own = snapshot_file(cache.path(), "a/b", "one", "quants/m.gguf");
        let foreign = elsewhere.path().join("m.gguf");
        std::fs::write(&foreign, b"other").unwrap();
        let second = cache.path().join(repo_folder("a/b")).join("snapshots/two");
        std::fs::create_dir_all(&second).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), second.join("quants")).unwrap();

        assert_eq!(
            pointers(&roots, "a/b", "main", "quants/m.gguf"),
            std::slice::from_ref(&own)
        );
        assert!(purge(&roots, "a/b", "main", "quants/m.gguf").unwrap());
        assert!(!own.exists());
        assert!(foreign.exists(), "a file outside the cache stays");
        assert!(pointers(&roots, "a/b", "main", "../two/quants/m.gguf").is_empty());
    }

    #[test]
    fn a_ref_that_is_a_path_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let refs = tmp.path().join("refs");
        fs::create_dir_all(&refs).unwrap();
        let other = tmp.path().join("other").display().to_string();
        for (text, commit) in [
            ("abc123\n", Some("abc123")),
            (other.as_str(), None),
            ("../other", None),
            ("..", None),
            ("", None),
        ] {
            fs::write(refs.join("main"), text).unwrap();
            assert_eq!(read_ref(tmp.path(), "main").as_deref(), commit, "{text}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_blob_kept_in_another_repos_folder_stays() {
        let cache = TempDir::new().unwrap();
        let repo = |id| cache.path().join(repo_folder(id));
        let theirs = repo("c/d").join("blobs");
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join("h"), b"x").unwrap();
        for (id, name) in [("a/b", "m.gguf"), ("c/d", "other.gguf")] {
            let dir = repo(id).join("snapshots/one");
            fs::create_dir_all(&dir).unwrap();
            std::os::unix::fs::symlink(theirs.join("h"), dir.join(name)).unwrap();
        }
        std::os::unix::fs::symlink(&theirs, repo("a/b").join("blobs")).unwrap();

        let roots = [cache.path().to_path_buf()];
        assert!(purge(&roots, "a/b", "main", "m.gguf").unwrap());
        assert!(theirs.join("h").exists());
        assert!(repo("c/d").join("snapshots/one/other.gguf").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_blob_another_repo_links_to_stays() {
        let cache = TempDir::new().unwrap();
        let repo = |id| cache.path().join(repo_folder(id));
        let own = repo("c/d").join("blobs");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("h"), b"x").unwrap();
        for (id, name) in [("a/b", "m.gguf"), ("c/d", "other.gguf")] {
            let dir = repo(id).join("snapshots/one");
            fs::create_dir_all(&dir).unwrap();
            std::os::unix::fs::symlink(own.join("h"), dir.join(name)).unwrap();
        }
        std::os::unix::fs::symlink(&own, repo("a/b").join("blobs")).unwrap();

        // The repo that owns the blob goes first; the other still reads it.
        let roots = [cache.path().to_path_buf()];
        assert!(purge(&roots, "c/d", "main", "other.gguf").unwrap());
        assert!(repo("a/b").join("snapshots/one/m.gguf").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_snapshots_folder_linked_to_another_repo_keeps_its_files() {
        let cache = TempDir::new().unwrap();
        let theirs = snapshot_file(cache.path(), "c/d", "one", "m.gguf");
        let own = cache.path().join(repo_folder("a/b"));
        fs::create_dir_all(&own).unwrap();
        let linked = theirs.parent().unwrap().parent().unwrap();
        std::os::unix::fs::symlink(linked, own.join("snapshots")).unwrap();

        let roots = [cache.path().to_path_buf()];
        assert!(!purge(&roots, "a/b", "main", "m.gguf").unwrap());
        assert!(theirs.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_linked_out_of_the_cache_keeps_its_files() {
        for linked in ["", "snapshots", "snapshots/one", "blobs"] {
            let (cache, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
            let repo = cache.path().join(repo_folder("a/b"));
            fs::create_dir_all(repo.join("snapshots/one")).unwrap();
            fs::create_dir_all(repo.join("blobs")).unwrap();
            fs::write(repo.join("blobs/h"), b"x").unwrap();
            std::os::unix::fs::symlink(repo.join("blobs/h"), repo.join("snapshots/one/m.gguf"))
                .unwrap();
            // Move one folder out of the cache and link to it.
            let inside = repo.join(linked);
            let moved = elsewhere.path().join("moved");
            fs::rename(&inside, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, repo.join(linked).components().as_path()).unwrap();

            let roots = [cache.path().to_path_buf()];
            purge(&roots, "a/b", "main", "m.gguf").unwrap();
            let kept = match linked {
                "" => moved.join("blobs/h"),
                "snapshots" => moved.join("one/m.gguf"),
                "snapshots/one" => moved.join("m.gguf"),
                _ => moved.join("h"),
            };
            assert!(kept.symlink_metadata().is_ok(), "linked {linked:?}");
        }
    }
}
