//! The llama.cpp `llama-server` binary the built-in cleanup models run on.
//! It is downloaded the first time a cleanup model is, never bundled, from the
//! pinned release, and checked against a hard-coded sha256 before anything in
//! the archive is unpacked.

use anyhow::{anyhow, bail, Context, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

/// The llama.cpp release the engine comes from.
pub const ENGINE_BUILD: &str = "b12969";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    TarGz,
    Zip,
}

#[derive(Debug)]
pub struct EngineArchive {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub kind: ArchiveKind,
}

pub const ARCHIVES: [(&str, &str, EngineArchive); 6] = [
    (
        "macos",
        "aarch64",
        EngineArchive {
            name: "llama-b12969-bin-macos-arm64.tar.gz",
            size: 17_066_056,
            sha256: "e0cc727cd259ab9d6019c42fac923bada1ea6b99399922ee80b0ade3f4ed61f9",
            kind: ArchiveKind::TarGz,
        },
    ),
    (
        "macos",
        "x86_64",
        EngineArchive {
            name: "llama-b12969-bin-macos-x64.tar.gz",
            size: 12_778_284,
            sha256: "4f721762584e9b7d237e82dbec634aad57b80c05ac9723948316ad5f413c3185",
            kind: ArchiveKind::TarGz,
        },
    ),
    (
        "linux",
        "aarch64",
        EngineArchive {
            name: "llama-b12969-bin-ubuntu-arm64.tar.gz",
            size: 19_312_648,
            sha256: "fb1c8c29ffc6c9caa23ada6b3c0263179e74f49a79f6332195ac2c9a6e159a0a",
            kind: ArchiveKind::TarGz,
        },
    ),
    (
        "linux",
        "x86_64",
        EngineArchive {
            name: "llama-b12969-bin-ubuntu-x64.tar.gz",
            size: 23_769_842,
            sha256: "12681bb29e1691d88f2687f7aaed3fae4a22195fa47c395335b12ec57c0dec86",
            kind: ArchiveKind::TarGz,
        },
    ),
    (
        "windows",
        "aarch64",
        EngineArchive {
            name: "llama-b12969-bin-win-cpu-arm64.zip",
            size: 13_533_041,
            sha256: "904ac36a348feb6d2be5f3c58b0251d37fd3245f6ef18e658499cf8841952df5",
            kind: ArchiveKind::Zip,
        },
    ),
    (
        "windows",
        "x86_64",
        EngineArchive {
            name: "llama-b12969-bin-win-cpu-x64.zip",
            size: 25_598_165,
            sha256: "c0a96cbe0db84bcaf9f7cd3d45b564320a33b5cfb44f3ddd258faa57fb0fe0e7",
            kind: ArchiveKind::Zip,
        },
    ),
];

/// The archive for an OS and CPU, as `std::env::consts` names them.
pub fn archive_for(os: &str, arch: &str) -> Option<&'static EngineArchive> {
    ARCHIVES
        .iter()
        .find(|(o, a, _)| *o == os && *a == arch)
        .map(|(_, _, archive)| archive)
}

/// The archive for this machine.
pub fn current_archive() -> Option<&'static EngineArchive> {
    archive_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn archive_url(archive: &EngineArchive) -> String {
    format!(
        "https://github.com/ggml-org/llama.cpp/releases/download/{ENGINE_BUILD}/{}",
        archive.name
    )
}

pub fn server_binary_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

/// `<app data>/cleanup-engine/<build>/`
pub fn engine_dir(root: &Path) -> PathBuf {
    root.join(ENGINE_BUILD)
}

pub fn server_binary(root: &Path) -> PathBuf {
    engine_dir(root).join(server_binary_name())
}

pub fn is_installed(root: &Path) -> bool {
    server_binary(root).is_file()
}

/// Checks the whole archive against `expected`. On a mismatch, or when it can't
/// be read, the archive is deleted and the call fails.
pub fn verify_archive_sha256(path: &Path, expected: &str) -> Result<()> {
    match crate::utils::file_sha256(path) {
        Ok(actual) if actual.eq_ignore_ascii_case(expected) => Ok(()),
        Ok(_) => {
            let _ = fs::remove_file(path);
            bail!("The Proofreading engine download is corrupt (checksum mismatch). Try again.")
        }
        Err(e) => {
            let _ = fs::remove_file(path);
            Err(anyhow!(
                "Could not check the Proofreading engine download: {e}"
            ))
        }
    }
}

/// The parts of an archive entry's path, or `None` when the path is unsafe: a
/// `..`, an absolute path, a drive prefix, or nothing at all.
pub fn safe_entry_components(raw: &str) -> Option<Vec<String>> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            other => parts.push(other.to_string()),
        }
    }
    if parts.is_empty() {
        return None;
    }
    // Belt and braces: the platform's own parser must agree.
    if Path::new(raw).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return None;
    }
    Some(parts)
}

fn is_shared_library(name: &str) -> bool {
    name.ends_with(".dylib")
        || name.ends_with(".dll")
        || name.ends_with(".so")
        || name.contains(".so.")
}

/// Whether the server needs this file: the server itself, and the shared
/// libraries it loads. The other llama.cpp tools' private libraries are left out.
pub fn is_wanted(file_name: &str) -> bool {
    if file_name == server_binary_name() {
        return true;
    }
    if !is_shared_library(file_name) {
        return false;
    }
    !(file_name.contains("-impl") && !file_name.contains("server-impl"))
}

fn write_entry(dest_dir: &Path, name: &str, reader: &mut dyn Read, unix_exec: bool) -> Result<()> {
    let target = dest_dir.join(name);
    let mut out = File::create(&target).with_context(|| format!("create {name}"))?;
    std::io::copy(reader, &mut out)?;
    out.flush()?;
    drop(out);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if unix_exec { 0o755 } else { 0o644 };
        fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = unix_exec;
    Ok(())
}

fn extract_tar_gz(archive: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let raw = entry.path_bytes().into_owned();
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let parts = safe_entry_components(&raw)
            .ok_or_else(|| anyhow!("The Proofreading engine archive has an unsafe path"))?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let name = parts.last().expect("components are never empty").clone();
        if !is_wanted(&name) {
            continue;
        }
        if kind.is_symlink() {
            #[cfg(unix)]
            {
                let link = entry
                    .link_name()?
                    .map(|l| l.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let link_parts = safe_entry_components(&link)
                    .ok_or_else(|| anyhow!("The Proofreading engine archive has an unsafe link"))?;
                if link_parts.len() != 1 {
                    bail!("The Proofreading engine archive has an unsafe link");
                }
                std::os::unix::fs::symlink(&link_parts[0], dest_dir.join(&name))?;
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let exec = name == server_binary_name();
        write_entry(dest_dir, &name, &mut entry, exec)?;
    }
    Ok(())
}

fn extract_zip(archive: &Path, dest_dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let entry_name = entry
            .name()
            .map_err(|_| anyhow!("The Proofreading engine archive has an unreadable path"))?
            .to_string();
        let parts = safe_entry_components(&entry_name)
            .ok_or_else(|| anyhow!("The Proofreading engine archive has an unsafe path"))?;
        if entry.is_dir() {
            continue;
        }
        let name = parts.last().expect("components are never empty").clone();
        if !is_wanted(&name) {
            continue;
        }
        let exec = name == server_binary_name();
        write_entry(dest_dir, &name, &mut entry, exec)?;
    }
    Ok(())
}

/// Checks `archive_path` against the archive's sha256, then unpacks the server
/// and its libraries into `engine_dir(root)`. The archive is deleted either way.
/// Nothing lands in the final directory unless the whole archive unpacked.
pub fn install_archive(archive_path: &Path, archive: &EngineArchive, root: &Path) -> Result<()> {
    verify_archive_sha256(archive_path, archive.sha256)?;
    let result = (|| {
        let final_dir = engine_dir(root);
        let staging = root.join(format!("{ENGINE_BUILD}.installing"));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)?;
        let unpacked = match archive.kind {
            ArchiveKind::TarGz => extract_tar_gz(archive_path, &staging),
            ArchiveKind::Zip => extract_zip(archive_path, &staging),
        };
        if let Err(e) = unpacked {
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
        if !staging.join(server_binary_name()).is_file() {
            let _ = fs::remove_dir_all(&staging);
            bail!(
                "The Proofreading engine archive has no {}",
                server_binary_name()
            );
        }
        let _ = fs::remove_dir_all(&final_dir);
        fs::rename(&staging, &final_dir)?;
        Ok(())
    })();
    let _ = fs::remove_file(archive_path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Write;

    fn sha_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            // Written raw so the tar crate's own `..` refusal doesn't hide the case.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        let tar_bytes = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn spec(bytes: &[u8]) -> (EngineArchive, String) {
        let sha = sha_hex(bytes);
        let archive = EngineArchive {
            name: "test.tar.gz",
            size: bytes.len() as u64,
            // Leaked: tests only, and the struct wants a 'static str.
            sha256: Box::leak(sha.clone().into_boxed_str()),
            kind: ArchiveKind::TarGz,
        };
        (archive, sha)
    }

    #[test]
    fn the_six_archives_are_pinned_to_the_build() {
        assert_eq!(ARCHIVES.len(), 6);
        for (_, _, a) in &ARCHIVES {
            assert!(a.name.starts_with("llama-b12969-bin-"));
            assert_eq!(a.sha256.len(), 64);
            assert!(archive_url(a).starts_with(
                "https://github.com/ggml-org/llama.cpp/releases/download/b12969/llama-b12969-"
            ));
        }
        let linux = archive_for("linux", "x86_64").unwrap();
        assert_eq!(linux.size, 23_769_842);
        assert_eq!(linux.kind, ArchiveKind::TarGz);
        assert_eq!(
            archive_for("windows", "x86_64").unwrap().kind,
            ArchiveKind::Zip
        );
        assert!(archive_for("freebsd", "x86_64").is_none());
    }

    #[test]
    fn path_traversal_and_absolute_paths_are_rejected() {
        for bad in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "\\windows\\evil",
            "C:\\evil.dll",
            "c:/evil",
            "a\\..\\evil",
            "",
            "./",
            "a\0b",
        ] {
            assert_eq!(safe_entry_components(bad), None, "{bad:?}");
        }
        assert_eq!(
            safe_entry_components("llama-b12969/llama-server"),
            Some(vec!["llama-b12969".to_string(), "llama-server".to_string()])
        );
        assert_eq!(
            safe_entry_components("./libggml.so.1"),
            Some(vec!["libggml.so.1".to_string()])
        );
    }

    #[test]
    fn only_the_server_and_its_libraries_are_wanted() {
        let server = server_binary_name();
        assert!(is_wanted(server));
        assert!(is_wanted("libggml.so.1"));
        assert!(is_wanted("libggml-base.1.dylib"));
        assert!(is_wanted("ggml-cpu-haswell.dll"));
        assert!(is_wanted("libllama-server-impl.so"));
        assert!(!is_wanted("libllama-bench-impl.so"));
        assert!(!is_wanted("llama-cli"));
        assert!(!is_wanted("LICENSE"));
    }

    #[test]
    fn an_archive_with_a_traversal_entry_is_refused_and_installs_nothing() {
        let bytes = tar_gz(&[("llama-b12969/llama-server", b"bin"), ("../evil", b"bad")]);
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("a.tar.gz");
        fs::write(&archive_path, &bytes).unwrap();
        let (archive, _) = spec(&bytes);
        let root = dir.path().join("cleanup-engine");
        fs::create_dir_all(&root).unwrap();

        let err = install_archive(&archive_path, &archive, &root).unwrap_err();
        assert!(err.to_string().contains("unsafe path"), "{err}");
        assert!(!is_installed(&root));
        assert!(!root.join("b12969").exists());
        assert!(!root.join("b12969.installing").exists());
        assert!(!dir.path().join("evil").exists());
        assert!(!root.join("evil").exists());
    }

    #[test]
    fn an_absolute_entry_is_refused() {
        let bytes = tar_gz(&[("/tmp/evil", b"bad")]);
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("a.tar.gz");
        fs::write(&archive_path, &bytes).unwrap();
        let (archive, _) = spec(&bytes);
        let err = install_archive(&archive_path, &archive, dir.path()).unwrap_err();
        assert!(err.to_string().contains("unsafe path"), "{err}");
    }

    #[test]
    fn a_sha256_mismatch_deletes_the_archive_and_fails() {
        let bytes = tar_gz(&[("llama-b12969/llama-server", b"bin")]);
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("a.tar.gz");
        fs::write(&archive_path, &bytes).unwrap();
        let archive = EngineArchive {
            name: "test.tar.gz",
            size: bytes.len() as u64,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            kind: ArchiveKind::TarGz,
        };
        let err = install_archive(&archive_path, &archive, dir.path()).unwrap_err();
        assert!(err.to_string().contains("checksum mismatch"), "{err}");
        assert!(!archive_path.exists(), "the archive must be deleted");
        assert!(!is_installed(dir.path()));
    }

    #[test]
    fn a_good_archive_installs_the_server_and_libraries_only() {
        let bytes = tar_gz(&[
            ("llama-b12969/llama-server", b"server"),
            ("llama-b12969/libggml.so.1.1.1", b"lib"),
            ("llama-b12969/llama-cli", b"cli"),
            ("llama-b12969/libllama-bench-impl.so", b"impl"),
            ("llama-b12969/LICENSE", b"mit"),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("a.tar.gz");
        fs::write(&archive_path, &bytes).unwrap();
        let (archive, _) = spec(&bytes);
        let root = dir.path().join("cleanup-engine");
        fs::create_dir_all(&root).unwrap();

        // The server name is platform specific; the fixture uses the unix one.
        if cfg!(windows) {
            return;
        }
        install_archive(&archive_path, &archive, &root).unwrap();
        assert!(is_installed(&root));
        let dir_of = engine_dir(&root);
        assert!(dir_of.join("libggml.so.1.1.1").is_file());
        assert!(!dir_of.join("llama-cli").exists());
        assert!(!dir_of.join("libllama-bench-impl.so").exists());
        assert!(!dir_of.join("LICENSE").exists());
        assert!(!archive_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(server_binary(&root))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111, "the server must be executable");
        }
    }
}
