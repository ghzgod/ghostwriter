//! Dictation audio at rest.
//!
//! Each recording is sealed with its own random 256-bit key (ChaCha20-Poly1305)
//! and written as `nonce || ciphertext || tag` to a `.gwa` file. The key lives
//! only in the history database. Erasing a recording destroys that key, which
//! is what makes the file unrecoverable on SSDs and copy-on-write file systems,
//! where overwriting in place does not reach the old blocks. The zero-overwrite
//! of the file is an extra for spinning disks.
//!
//! Recordings made before this existed are plain `.wav` files with no key; they
//! stay readable and are erased by overwrite and removal.

use anyhow::{anyhow, bail, Result};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Write};
use std::path::Path;
use zeroize::Zeroizing;

use crate::audio_toolkit::audio::write_wav;
use crate::settings::HistoryRetention;

/// Extension of an encrypted recording.
pub const ENCRYPTED_EXT: &str = "gwa";

const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;
/// What `write_wav` puts before the samples.
const WAV_HEADER_LEN: usize = 44;

/// A recording a history entry points at: its file in the recordings folder
/// and the hex key that opens it (`None` for a plain WAV). Both empty means the
/// entry has no audio.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredAudio {
    pub file_name: String,
    pub key: Option<String>,
}

impl StoredAudio {
    /// An entry whose audio was never written.
    pub fn none() -> Self {
        Self::default()
    }
}

/// Whether a dictation's audio is written to disk at all. A recording never
/// outlives its entry, so it also needs history to be saving dictations.
pub fn keep_audio(history: HistoryRetention, recording: HistoryRetention) -> bool {
    history.saves_dictations() && recording.saves_dictations()
}

fn new_key() -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    SystemRandom::new()
        .fill(&mut key[..])
        .map_err(|_| anyhow!("The system random number generator failed"))?;
    Ok(key)
}

fn key_to_hex(key: &[u8; KEY_LEN]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_from_hex(hex: &str) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    if hex.len() != KEY_LEN * 2 || !hex.is_ascii() {
        bail!("The recording key is malformed");
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| anyhow!("The recording key is malformed"))?;
    }
    Ok(key)
}

fn sealing_key(key: &[u8; KEY_LEN]) -> Result<LessSafeKey> {
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key)
        .map_err(|_| anyhow!("The recording key is unusable"))?;
    Ok(LessSafeKey::new(unbound))
}

/// Turns `plaintext` into `nonce || ciphertext || tag` under `key`, in the
/// same buffer when it has the room.
fn encrypt(key: &[u8; KEY_LEN], mut plaintext: Zeroizing<Vec<u8>>) -> Result<Vec<u8>> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| anyhow!("The system random number generator failed"))?;
    let len = plaintext.len();
    if plaintext.capacity() - len < NONCE_LEN + TAG_LEN {
        // Growing in place could leave an unwiped copy behind.
        let mut roomy = Zeroizing::new(Vec::new());
        roomy.try_reserve_exact(NONCE_LEN + len + TAG_LEN)?;
        roomy.extend_from_slice(&plaintext);
        plaintext = roomy;
    }
    plaintext.splice(0..0, nonce_bytes);
    let tag = sealing_key(key)?
        .seal_in_place_separate_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::empty(),
            &mut plaintext[NONCE_LEN..],
        )
        .map_err(|_| anyhow!("Encrypting the recording failed"))?;
    plaintext.extend_from_slice(tag.as_ref());
    // Sealed now, so there is nothing left to wipe.
    Ok(std::mem::take(&mut *plaintext))
}

/// The plaintext of `sealed`, decrypted in place, or an error when the key is
/// wrong or the file was changed.
fn decrypt(key: &[u8; KEY_LEN], mut sealed: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        bail!("The recording is too short to be valid");
    }
    let (nonce, body) = sealed.split_at_mut(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce)
        .map_err(|_| anyhow!("The recording has no valid nonce"))?;
    let plain_len = sealing_key(key)?
        .open_in_place(nonce, Aad::empty(), body)
        .map_err(|_| anyhow!("The recording could not be decrypted"))?
        .len();
    sealed.drain(..NONCE_LEN);
    sealed.truncate(plain_len);
    Ok(sealed)
}

/// 16 kHz mono 16-bit PCM WAV bytes, the format `save_wav_file` writes, with
/// room to be sealed in place.
pub(crate) fn encode_wav(samples: &[f32]) -> Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(NONCE_LEN + WAV_HEADER_LEN + samples.len() * 2 + TAG_LEN)?;
    let mut cursor = Cursor::new(buffer);
    write_wav(&mut cursor, samples)?;
    Ok(Zeroizing::new(cursor.into_inner()))
}

/// The bytes [`encode_wav`] makes, from samples that come a block at a time.
/// Growing copies into a new buffer and wipes the old one.
pub(crate) struct WavBuffer {
    bytes: Zeroizing<Vec<u8>>,
}

impl WavBuffer {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Zeroizing::new(vec![0; WAV_HEADER_LEN]),
        }
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> Result<()> {
        let len = self.bytes.len() + samples.len() * 2;
        if self.bytes.capacity() < len + NONCE_LEN + TAG_LEN {
            let mut roomy = Zeroizing::new(Vec::new());
            roomy.try_reserve_exact(len + len / 4 + NONCE_LEN + TAG_LEN)?;
            roomy.extend_from_slice(&self.bytes);
            self.bytes = roomy;
        }
        for sample in samples {
            let value = (sample * i16::MAX as f32) as i16;
            self.bytes.extend_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }

    /// Writes the header, now that the length is known.
    pub(crate) fn finish(mut self) -> Result<Zeroizing<Vec<u8>>> {
        let mut header = Cursor::new(Vec::new());
        write_wav(&mut header, &[])?;
        let header = header.into_inner();
        if header.len() != WAV_HEADER_LEN {
            bail!("Unexpected WAV header");
        }
        let data = u32::try_from(self.bytes.len() - WAV_HEADER_LEN)?;
        self.bytes[..WAV_HEADER_LEN].copy_from_slice(&header);
        self.bytes[4..8].copy_from_slice(&(data + WAV_HEADER_LEN as u32 - 8).to_le_bytes());
        self.bytes[WAV_HEADER_LEN - 4..WAV_HEADER_LEN].copy_from_slice(&data.to_le_bytes());
        Ok(self.bytes)
    }
}

/// Normalised samples of WAV `bytes`, as `read_wav_samples` reads a file.
pub fn wav_samples(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(reader.len() as usize)?;
    for sample in reader.samples::<i16>() {
        samples.push(sample? as f32 / i16::MAX as f32);
    }
    Ok(samples)
}

/// Start of the file name of an imported file's recording. The orphan sweep
/// relies on it to tell an import's leftovers from other plain WAVs.
pub const IMPORT_PREFIX: &str = "ghostwriter-file";

/// Fresh ids tried before a save gives up on finding a free name.
const NAME_ATTEMPTS: usize = 4;

/// `<prefix>-<stamp>-<random hex>`. The clock alone can repeat.
pub(crate) fn fresh_stem(prefix: &str, stamp_ms: i64) -> Result<String> {
    let mut random = [0u8; 4];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| anyhow!("The system random number generator failed"))?;
    Ok(format!(
        "{prefix}-{stamp_ms}-{:08x}",
        u32::from_be_bytes(random)
    ))
}

/// Creates `path` and fills it through `partial`, so a crash never leaves a
/// partial recording. Both are claimed with `create_new`: an existing file is
/// reported as `AlreadyExists` and left alone.
fn publish(
    path: &Path,
    partial: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let claim = |target: &Path| OpenOptions::new().write(true).create_new(true).open(target);
    drop(claim(path)?);
    let mut file = match claim(partial) {
        Ok(file) => file,
        Err(e) => {
            let _ = fs::remove_file(path);
            return Err(e);
        }
    };
    let written = write(&mut file).and_then(|()| file.sync_all());
    drop(file);
    // Only the empty reservation made above is replaced.
    let published = written.and_then(|()| fs::rename(partial, path));
    if published.is_err() {
        let _ = fs::remove_file(partial);
        let _ = fs::remove_file(path);
    }
    published
}

/// Seals WAV `wav` into a new `<stem>.gwa` in `dir` and checks it reads back.
pub(crate) fn store_named(
    dir: &Path,
    wav: Zeroizing<Vec<u8>>,
    mut next_stem: impl FnMut() -> Result<String>,
) -> Result<StoredAudio> {
    let key = new_key()?;
    let written = digest(&SHA256, &wav);
    let sealed = encrypt(&key, wav)?;
    let mut free = None;
    for _ in 0..NAME_ATTEMPTS {
        let file_name = format!("{}.{ENCRYPTED_EXT}", next_stem()?);
        let path = dir.join(&file_name);
        let partial = dir.join(format!("{file_name}.partial"));
        match publish(&path, &partial, |file| file.write_all(&sealed)) {
            Ok(()) => {
                free = Some(file_name);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let file_name = free.ok_or_else(|| anyhow!("No free name for the recording"))?;

    // Only one copy at a time: the read back replaces what was written.
    drop(sealed);
    let path = dir.join(&file_name);
    let stored = StoredAudio {
        file_name,
        key: Some(key_to_hex(&key)),
    };
    let verified = read_recording(&path, stored.key.as_deref()).and_then(|back| {
        if digest(&SHA256, &back).as_ref() == written.as_ref() {
            Ok(())
        } else {
            bail!("The stored recording does not read back as written")
        }
    });
    if let Err(e) = verified {
        let _ = erase_file(&path);
        return Err(e);
    }
    Ok(stored)
}

/// Encrypts WAV bytes, unchanged, into a new recording named after `prefix`.
/// Nothing but ciphertext reaches the disk.
pub fn store_wav(dir: &Path, prefix: &str, wav: Zeroizing<Vec<u8>>) -> Result<StoredAudio> {
    let stamp = chrono::Utc::now().timestamp_millis();
    store_named(dir, wav, || fresh_stem(prefix, stamp))
}

/// [`store_wav`] for captured or decoded samples.
pub fn store_recording(dir: &Path, prefix: &str, samples: &[f32]) -> Result<StoredAudio> {
    store_wav(dir, prefix, encode_wav(samples)?)
}

/// Length of an encrypted recording, from its size: the header inside cannot
/// be read without the key.
pub fn encrypted_length_ms(path: &Path) -> Option<i64> {
    let overhead = (NONCE_LEN + TAG_LEN + WAV_HEADER_LEN) as u64;
    let data = fs::metadata(path).ok()?.len().checked_sub(overhead)?;
    let rate = u64::from(crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE);
    i64::try_from(data / 2 * 1000 / rate).ok()
}

/// The WAV bytes of the recording at `path`: decrypted with `key`, or read as
/// is when there is no key (a plain WAV from before encryption).
pub fn read_recording(path: &Path, key: Option<&str>) -> Result<Zeroizing<Vec<u8>>> {
    let data = Zeroizing::new(fs::read(path)?);
    match key {
        Some(hex) => decrypt(&*key_from_hex(hex)?, data),
        None => Ok(data),
    }
}

/// Overwrites the file with zeros once, syncs, and removes it. A missing file
/// is not an error. Best effort on top of destroying the key: it cannot reach
/// blocks an SSD or a snapshot kept.
pub fn erase_file(path: &Path) -> std::io::Result<()> {
    let len = match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a recording file",
            ));
        }
        #[cfg(unix)]
        Ok(meta) if std::os::unix::fs::MetadataExt::nlink(&meta) > 1 => {
            // Overwriting this name would also erase another copy.
            return fs::remove_file(path);
        }
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let overwritten = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).open(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::Storage::FileSystem::{
                GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
            };

            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: the file owns the handle until after the query, and
            // info is writable. Never zero another name for the same file.
            unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
                .map_err(io::Error::other)?;
            if info.nNumberOfLinks > 1 {
                return Ok(());
            }
        }
        let zeros = [0u8; 64 * 1024];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            file.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        file.sync_all()
    })();
    // Removed even when the overwrite failed (a read-only file, say). It is
    // gone then, and trying again could only hit a new file of that name.
    fs::remove_file(path)?;
    if let Err(e) = overwritten {
        log::warn!("A recording was removed but not overwritten: {e}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use HistoryRetention::*;

    fn samples() -> Vec<f32> {
        (0..1600).map(|i| (i as f32 / 1600.0) - 0.5).collect()
    }

    fn plain(bytes: &[u8]) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(bytes.to_vec())
    }

    #[test]
    fn a_wav_built_in_blocks_is_the_same_as_one_built_whole() {
        let samples: Vec<f32> = (0..5_000).map(|i| (i as f32 / 40.0).sin()).collect();
        let mut buffer = WavBuffer::new();
        for block in samples.chunks(700) {
            buffer.push(block).unwrap();
        }
        assert_eq!(*buffer.finish().unwrap(), *encode_wav(&samples).unwrap());
    }

    #[test]
    fn encrypt_then_decrypt_returns_the_plaintext() {
        let key = new_key().unwrap();
        let sealed = encrypt(&key, plain(b"hello recording")).unwrap();
        assert_eq!(sealed.len(), NONCE_LEN + 15 + TAG_LEN);
        assert!(!sealed.windows(15).any(|w| w == b"hello recording"));
        assert_eq!(
            &**decrypt(&key, plain(&sealed)).unwrap(),
            b"hello recording"
        );
    }

    #[test]
    fn a_wrong_key_or_a_changed_file_fails_to_decrypt() {
        let key = new_key().unwrap();
        let other = new_key().unwrap();
        let mut sealed = encrypt(&key, plain(b"secret")).unwrap();
        assert!(decrypt(&other, plain(&sealed)).is_err());
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(decrypt(&key, plain(&sealed)).is_err());
        assert!(decrypt(&key, plain(&[0u8; 5])).is_err());
    }

    #[test]
    fn keys_round_trip_as_hex_and_reject_garbage() {
        let key = new_key().unwrap();
        let hex = key_to_hex(&key);
        assert_eq!(hex.len(), 64);
        assert_eq!(*key_from_hex(&hex).unwrap(), *key);
        assert!(key_from_hex("abc").is_err());
        assert!(key_from_hex(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn a_stored_recording_reads_back_as_the_same_audio() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store_recording(dir.path(), "ghostwriter", &samples()).unwrap();
        assert!(stored.file_name.starts_with("ghostwriter-"));
        assert!(stored.file_name.ends_with(".gwa"));
        let path = dir.path().join(&stored.file_name);

        let on_disk = fs::read(&path).unwrap();
        assert!(!on_disk.starts_with(b"RIFF"), "the file is ciphertext");
        let wav = read_recording(&path, stored.key.as_deref()).unwrap();
        assert!(wav.starts_with(b"RIFF"));
        let back = wav_samples(&wav).unwrap();
        assert_eq!(back.len(), 1600);
        assert!((back[0] - samples()[0]).abs() < 1e-3);
        // No partial file is left beside it.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        let wrong = key_to_hex(&new_key().unwrap());
        assert!(read_recording(&path, Some(&wrong)).is_err());
    }

    #[test]
    fn a_plain_wav_reads_without_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.wav");
        crate::audio_toolkit::save_wav_file(&path, &samples()).unwrap();
        let wav = read_recording(&path, None).unwrap();
        assert_eq!(wav_samples(&wav).unwrap().len(), 1600);
    }

    #[test]
    fn erasing_a_file_removes_it_and_a_missing_file_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.gwa");
        fs::write(&path, vec![7u8; 200_000]).unwrap();
        erase_file(&path).unwrap();
        assert!(!path.exists());
        erase_file(&path).unwrap();
    }

    #[test]
    fn audio_is_written_only_when_history_and_recordings_both_keep() {
        assert!(keep_audio(Last5, Last5));
        assert!(keep_audio(Forever, Month1));
        assert!(!keep_audio(Last5, Off), "recordings off");
        assert!(!keep_audio(Off, Forever), "history off");
        assert!(!keep_audio(Off, Off));
    }

    #[test]
    fn an_existing_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("taken.gwa"), b"earlier").unwrap();
        fs::write(dir.path().join("busy.gwa.partial"), b"half").unwrap();
        let mut stems = ["taken", "busy", "free"].into_iter();
        let stored = store_named(dir.path(), Zeroizing::new(b"wav".to_vec()), || {
            Ok(stems.next().unwrap().into())
        })
        .unwrap();
        assert_eq!(stored.file_name, "free.gwa");
        assert_eq!(fs::read(dir.path().join("taken.gwa")).unwrap(), b"earlier");
        assert_eq!(
            fs::read(dir.path().join("busy.gwa.partial")).unwrap(),
            b"half"
        );
        assert!(
            !dir.path().join("busy.gwa").exists(),
            "reservation released"
        );

        assert!(
            store_named(dir.path(), Zeroizing::new(b"wav".to_vec()), || Ok(
                "taken".into()
            ))
            .is_err()
        );
        assert_eq!(fs::read(dir.path().join("taken.gwa")).unwrap(), b"earlier");
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let failed = publish(
            &dir.path().join("a.gwa"),
            &dir.path().join("a.gwa.partial"),
            |file| {
                file.write_all(b"part")?;
                Err(io::Error::other("disk full"))
            },
        );
        assert!(failed.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(store_recording(&dir.path().join("missing"), "g", &samples()).is_err());
    }

    #[test]
    fn an_encrypted_length_comes_from_the_file_size() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store_recording(dir.path(), "g", &samples()).unwrap();
        let path = dir.path().join(stored.file_name);
        assert_eq!(encrypted_length_ms(&path), Some(100));
    }
}
