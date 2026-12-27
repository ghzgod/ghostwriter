//! Decodes a file's audio (or a video's sound track) to 16 kHz mono, the
//! format every recording is transcribed and kept in.

use anyhow::{anyhow, Context, Result};
use log::{debug, warn};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CodecParameters, CodecRegistry, DecoderOptions, CODEC_TYPE_AAC, CODEC_TYPE_MP3, CODEC_TYPE_NULL,
};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia_adapter_libopus::OpusDecoder;

use crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE;

/// Frames the resampler takes per step.
const RESAMPLER_CHUNK_FRAMES: usize = 1024;

/// The longest file that is decoded: 8 hours at 16 kHz, which is 1.8 GB of
/// samples while it is transcribed.
const MAX_SAMPLES: usize = 8 * 60 * 60 * WHISPER_SAMPLE_RATE as usize;

/// The sample rates a file can have. The resampler's buffers grow with the
/// rate, so a damaged file could ask for more memory than there is.
const SAMPLE_RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;

/// The file holds more audio than [`MAX_SAMPLES`].
#[derive(Debug)]
pub struct TooLong;

impl std::fmt::Display for TooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The file is longer than 8 hours")
    }
}

impl std::error::Error for TooLong {}

/// Symphonia's decoders plus libopus for Opus.
fn codecs() -> &'static CodecRegistry {
    static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_all::<OpusDecoder>();
        registry
    });
    &CODECS
}

/// The whole of `path`'s first audio track, downmixed to mono and resampled
/// to 16 kHz.
pub fn decode_audio_file(path: &Path) -> Result<Vec<f32>> {
    let mut samples = Vec::new();
    decode_audio_blocks(path, &mut |block| {
        samples.try_reserve(block.len())?;
        samples.extend_from_slice(block);
        Ok(())
    })?;
    Ok(samples)
}

/// Whether so much of a file couldn't be read that what is left isn't the
/// recording anymore: more than a tenth of its packets.
fn too_damaged(lost: usize, read: usize) -> bool {
    lost > (lost + read) / 10
}

/// Whether `bytes` is what a program that streams a WAV or AIFF writes for a
/// size it doesn't know yet: close to the most that 31 or 32 bits hold.
fn unknown_size(bytes: u64) -> bool {
    (0x7F00_0000..=0x8000_0000).contains(&bytes) || bytes >= 0xFFFF_0000
}

/// The size a WAV file states for its sound.
fn wav_data_size(file: &mut (impl Read + Seek)) -> Option<u64> {
    let mut head = [0; 12];
    file.read_exact(&mut head).ok()?;
    if !head.starts_with(b"RIFF") || !head.ends_with(b"WAVE") {
        return None;
    }
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        if chunk.starts_with(b"data") {
            return Some(size.into());
        }
        // A chunk of an odd size has a byte after it.
        file.seek(SeekFrom::Current(i64::from(size) + i64::from(size % 2)))
            .ok()?;
    }
}

/// How many seconds `params` says the track runs, when its file states that and
/// isn't only a guess from its size. `wav_size` is from [`wav_data_size`].
fn stated_seconds(params: &CodecParameters, wav_size: Option<u64>) -> Option<f64> {
    let frames = params.n_frames.filter(|&n| n < u64::from(u32::MAX))?;
    // An MP3 without the encoder's own tag and a bare AAC stream hold no length.
    if params.codec == CODEC_TYPE_MP3 && params.delay.is_none()
        || params.codec == CODEC_TYPE_AAC && params.extra_data.is_none()
    {
        return None;
    }
    let size = wav_size.or_else(|| {
        params.max_frames_per_packet?;
        let sample = u64::from(params.bits_per_sample?.div_ceil(8));
        Some(frames * params.channels?.count() as u64 * sample)
    });
    if size.is_some_and(unknown_size) {
        return None;
    }
    let time = params.time_base?.calc_time(frames);
    Some(time.seconds as f64 + time.frac)
}

/// Whether a file that states `stated` seconds and held only `there` was cut
/// off: more than a tenth is missing. Half a second is an encoder's padding.
fn cut_off(stated: f64, there: f64) -> bool {
    stated - there > (stated / 10.0).max(0.5)
}

/// [`decode_audio_file`] handed to `take` a block at a time, so the audio is
/// never held whole here.
pub fn decode_audio_blocks(path: &Path, take: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()> {
    // The log these errors reach names no file.
    let mut file = File::open(path).context("Failed to open the file")?;
    let wav_size = wav_data_size(&mut file);
    file.rewind().context("Failed to read the file")?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| anyhow!("Not a supported audio or video file: {}", e))?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| anyhow!("The file has no audio track"))?;
    let track_id = track.id;
    let stated = stated_seconds(&track.codec_params, wav_size);
    // How far the file goes in any track: a video can outlast its sound.
    let mut there = 0.0_f64;
    let time_bases: Vec<_> = format
        .tracks()
        .iter()
        .map(|t| (t.id, t.codec_params.time_base))
        .collect();
    let mut decoder = codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| anyhow!("The file's audio format is not supported: {}", e))?;

    // Built on the first packet, which gives the sample rate.
    let mut resampled: Option<Resampled> = None;
    let mut buffer: Option<SampleBuffer<f32>> = None;
    let (mut lost, mut read) = (0, 0);

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // The end of the stream.
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(e) => return Err(anyhow!("Failed to read the file: {}", e)),
        };
        let time_base = time_bases
            .iter()
            .find(|(id, _)| *id == packet.track_id())
            .and_then(|(_, base)| *base);
        if let Some(base) = time_base {
            let end = base.calc_time(packet.ts().saturating_add(packet.dur()));
            there = there.max(end.seconds as f64 + end.frac);
        }
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // A damaged packet loses only its own audio.
            Err(SymphoniaError::DecodeError(e)) => {
                warn!("Skipping an undecodable packet: {}", e);
                lost += 1;
                continue;
            }
            Err(e) => return Err(anyhow!("Failed to decode the file: {}", e)),
        };
        read += 1;
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let resampled = match &mut resampled {
            None => resampled.insert(Resampled::new(spec.rate)?),
            Some(r) if r.rate != spec.rate => {
                return Err(anyhow!("The file's sample rate changes partway through"));
            }
            Some(r) => r,
        };
        let packet_frames = decoded.capacity() as u64;
        if buffer
            .as_ref()
            .is_none_or(|b| b.capacity() < decoded.capacity() * channels)
        {
            buffer = Some(SampleBuffer::new(packet_frames, spec));
        }
        let buffer = buffer.as_mut().expect("buffer was just sized");
        buffer.copy_interleaved_ref(decoded);
        resampled.push(
            buffer
                .samples()
                .chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        )?;
        resampled.hand_over(take)?;
    }

    if too_damaged(lost, read) {
        return Err(anyhow!(
            "Too much of the file is damaged: {lost} of {} parts",
            lost + read
        ));
    }
    if let Some(stated) = stated.filter(|&stated| cut_off(stated, there)) {
        return Err(anyhow!(
            "The file ends early: {there:.0} of its {stated:.0} seconds are there"
        ));
    }
    let resampled = resampled.ok_or_else(|| anyhow!("The file has no audio"))?;
    debug!(
        "Decoded {:.1}s of audio at {} Hz",
        resampled.input_len as f64 / resampled.rate as f64,
        resampled.rate
    );
    let last = resampled.finish()?;
    if last.is_empty() {
        return Ok(());
    }
    take(&last)
}

/// Mono audio at the file's rate in, 16 kHz out, one resampler step at a
/// time, so the file's audio is never held whole at its own rate.
struct Resampled {
    rate: u32,
    /// Input frames taken in so far.
    input_len: usize,
    /// `None` when the file is already at 16 kHz.
    stage: Option<Stage>,
    output: Vec<f32>,
    /// Frames of the output already handed over.
    handed_over: usize,
    /// The most 16 kHz frames the whole output may reach.
    limit: usize,
}

struct Stage {
    resampler: Fft<f32>,
    /// Input not yet resampled: less than one step, plus the latest packet.
    pending: Vec<f32>,
    /// One step's output.
    scratch: Vec<f32>,
    /// Output frames of the resampler's delay still to drop.
    delay_left: usize,
}

impl Resampled {
    fn new(rate: u32) -> Result<Self> {
        if !SAMPLE_RATES.contains(&rate) {
            return Err(anyhow!("A sample rate of {} Hz is not supported", rate));
        }
        let target = WHISPER_SAMPLE_RATE as usize;
        let stage = if rate as usize == target {
            None
        } else {
            let resampler = Fft::<f32>::new(
                rate as usize,
                target,
                RESAMPLER_CHUNK_FRAMES,
                1,
                FixedSync::Input,
            )
            .map_err(|e| anyhow!("Failed to set up resampling from {} Hz: {}", rate, e))?;
            Some(Stage {
                pending: Vec::with_capacity(2 * resampler.input_frames_max()),
                scratch: vec![0.0; resampler.output_frames_max()],
                delay_left: resampler.output_delay(),
                resampler,
            })
        };
        Ok(Self {
            rate,
            input_len: 0,
            stage,
            output: Vec::new(),
            handed_over: 0,
            limit: MAX_SAMPLES,
        })
    }

    /// The 16 kHz length of `input_len` frames at the file's rate.
    fn expected_len(&self, input_len: usize) -> usize {
        match &self.stage {
            Some(stage) => (stage.resampler.resample_ratio() * input_len as f64).ceil() as usize,
            None => input_len,
        }
    }

    fn push(&mut self, samples: impl Iterator<Item = f32>) -> Result<()> {
        let Some(stage) = self.stage.as_mut() else {
            // Fallible, so a file too big for memory is an error, not an end.
            let more = samples.size_hint().0;
            if self.input_len.saturating_add(more) > self.limit {
                return Err(TooLong.into());
            }
            self.output.try_reserve(more)?;
            let before = self.output.len();
            self.output.extend(samples);
            self.input_len += self.output.len() - before;
            return Ok(());
        };
        let before = stage.pending.len();
        stage.pending.try_reserve(samples.size_hint().0)?;
        stage.pending.extend(samples);
        self.input_len += stage.pending.len() - before;
        if self.expected_len(self.input_len) > self.limit {
            return Err(TooLong.into());
        }
        let Some(stage) = self.stage.as_mut() else {
            return Ok(());
        };
        let mut taken = 0;
        while stage.pending.len() - taken >= stage.resampler.input_frames_next() {
            taken += stage.step(taken, None, &mut self.output)?;
        }
        stage.pending.drain(..taken);
        Ok(())
    }

    /// Gives what is resampled so far to `take`. The last frame-count is only
    /// known at the end, so nothing past the input's own length goes out.
    fn hand_over(&mut self, take: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()> {
        let certain = self.expected_len(self.input_len) - self.handed_over;
        let ready = self.output.len().min(certain);
        if ready > 0 {
            take(&self.output[..ready])?;
            self.output.drain(..ready);
            self.handed_over += ready;
        }
        Ok(())
    }

    /// The output that was not handed over yet.
    fn finish(mut self) -> Result<Vec<f32>> {
        let expected = self.expected_len(self.input_len) - self.handed_over;
        let Some(mut stage) = self.stage.take() else {
            return Ok(self.output);
        };
        let left = stage.pending.len();
        if left > 0 {
            stage.step(0, Some(left), &mut self.output)?;
        }
        // The resampler holds back its delay's worth; silence pushes it out.
        while self.output.len() < expected {
            stage.step(0, Some(0), &mut self.output)?;
        }
        self.output.truncate(expected);
        Ok(self.output)
    }
}

impl Stage {
    /// Resamples one step of `pending` from `offset` (or only `partial` of
    /// it, padded with silence) into `output`. Returns the frames it took.
    fn step(
        &mut self,
        offset: usize,
        partial: Option<usize>,
        output: &mut Vec<f32>,
    ) -> Result<usize> {
        let input = InterleavedSlice::new(&self.pending[..], 1, self.pending.len())
            .map_err(|e| anyhow!("Failed to resample: {}", e))?;
        let scratch_len = self.scratch.len();
        let mut out = InterleavedSlice::new_mut(&mut self.scratch[..], 1, scratch_len)
            .map_err(|e| anyhow!("Failed to resample: {}", e))?;
        let mut indexing = Indexing::new().input_offset(offset);
        indexing.partial_len = partial;
        let (taken, produced) = self
            .resampler
            .process_into_buffer(&input, &mut out, Some(&indexing))
            .map_err(|e| anyhow!("Failed to resample: {}", e))?;
        let dropped = self.delay_left.min(produced);
        self.delay_left -= dropped;
        output.try_reserve(produced - dropped)?;
        output.extend_from_slice(&self.scratch[dropped..produced]);
        Ok(taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};

    #[test]
    fn a_file_that_lost_more_than_a_tenth_is_too_damaged() {
        assert!(!too_damaged(0, 0));
        assert!(!too_damaged(10, 90));
        assert!(too_damaged(11, 89));
        assert!(too_damaged(1, 0));
    }

    #[test]
    fn a_recording_cut_off_partway_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("whole.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(&path, spec).unwrap();
        for sample in tone(16_000, 16_000 * 10) {
            writer
                .write_sample((sample * i16::MAX as f32) as i16)
                .unwrap();
        }
        writer.finalize().unwrap();
        let whole = std::fs::read(&path).unwrap();
        let part = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            decode_audio_file(&path)
        };
        assert_eq!(part("all.wav", &whole).unwrap().len(), 160_000);
        let half = &whole[..44 + 160_000];
        let error = part("half.wav", half).unwrap_err().to_string();
        assert!(error.contains("5 of its 10 seconds"), "{error}");
        // Only the very end is missing.
        assert!(part("nearly.wav", &whole[..44 + 310_000]).is_ok());
        // A recorder that streams its WAV doesn't know the size.
        for unknown in [u32::MAX, 0x7FFF_FFFF, 0x7FFF_F000] {
            let mut streamed = half.to_vec();
            streamed[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            streamed[40..44].copy_from_slice(&unknown.to_le_bytes());
            assert_eq!(part("streamed.wav", &streamed).unwrap().len(), 80_000);
        }
        // A long recording states a size near those and is cut off all the same.
        let mut long = half.to_vec();
        long[4..8].copy_from_slice(&2_760_000_036_u32.to_le_bytes());
        long[40..44].copy_from_slice(&2_760_000_000_u32.to_le_bytes());
        assert!(part("long.wav", &long).is_err());
        // Decimal samples state no bits each.
        let path = dir.path().join("float.wav");
        let spec = WavSpec {
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
            ..spec
        };
        let mut writer = WavWriter::create(&path, spec).unwrap();
        for sample in tone(16_000, 16_000) {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
        let mut streamed = std::fs::read(&path).unwrap();
        let data = streamed.windows(4).position(|w| w == b"data").unwrap();
        streamed[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        streamed[data + 4..data + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        let samples = part("streamed_float.wav", &streamed).unwrap();
        assert_eq!(samples.len(), 16_000);
    }

    #[test]
    fn errors_about_a_file_do_not_name_it() {
        let error = decode_audio_file(Path::new("/nowhere/quarterly plan.wav")).unwrap_err();
        assert!(!format!("{error:#}").contains("quarterly"), "{error:#}");
    }

    #[test]
    fn a_recording_with_damaged_packets_is_refused_and_not_cut_short() {
        let good = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tone_440hz_stereo_120ms.webm");
        let mut bytes = std::fs::read(good).unwrap();
        // Two of the packets say they hold no frames.
        let block = [0xa3, 0x41, 0x68, 0x81];
        let blocks: Vec<usize> = (0..bytes.len() - 8)
            .filter(|&at| bytes[at..].starts_with(&block))
            .collect();
        assert_eq!(blocks.len(), 8);
        for at in [blocks[3], blocks[5]] {
            bytes[at + 8] = 0;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("damaged.webm");
        std::fs::write(&path, bytes).unwrap();
        let error = decode_audio_file(&path).unwrap_err().to_string();
        assert!(error.contains("2 of 9"), "{error}");
    }

    #[test]
    fn a_damaged_sample_rate_is_refused_before_anything_is_allocated_for_it() {
        let dir = tempfile::tempdir().unwrap();
        for sample_rate in [1, 2_000_000_000] {
            let path = dir.path().join(format!("{sample_rate}.wav"));
            let spec = WavSpec {
                channels: 1,
                sample_rate,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            };
            let mut writer = WavWriter::create(&path, spec).unwrap();
            for _ in 0..4_096 {
                writer.write_sample(0i16).unwrap();
            }
            writer.finalize().unwrap();
            let error = decode_audio_file(&path).unwrap_err().to_string();
            assert!(error.contains("sample rate"), "{error}");
        }
    }

    #[test]
    fn stereo_44k_file_becomes_16k_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(&path, spec).unwrap();
        for sample in tone(44_100, 88_200) {
            let value = (sample * i16::MAX as f32) as i16;
            writer.write_sample(value).unwrap();
            writer.write_sample(value).unwrap();
        }
        writer.finalize().unwrap();

        let samples = decode_audio_file(&path).unwrap();

        assert_eq!(samples.len(), 32_000);
        let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((0.4..0.6).contains(&peak), "peak {}", peak);
    }

    #[test]
    fn opus_voice_notes_decode_to_16k_mono() {
        // A 1 s 440 Hz tone: Ogg Opus with 20 ms packets, and stereo WebM
        // with 120 ms packets, the largest Opus allows.
        for name in ["tone_440hz_mono.opus", "tone_440hz_stereo_120ms.webm"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name);

            let samples = decode_audio_file(&path).unwrap();

            // The last packet's padding isn't trimmed: up to 120 ms more.
            assert!(
                (16_000..=17_920).contains(&samples.len()),
                "{}: {} samples",
                name,
                samples.len()
            );
            let tone = &samples[1_600..14_400];
            let peak = tone.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.25, "{}: peak {}", name, peak);
            let crossings = tone
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count();
            // 0.8 s of 440 Hz crosses zero about 704 times.
            assert!(
                (690..=720).contains(&crossings),
                "{}: {} zero crossings",
                name,
                crossings
            );
        }
    }

    fn resample_in_packets(mono: &[f32], rate: u32, packet: usize) -> Vec<f32> {
        let mut resampled = Resampled::new(rate).unwrap();
        for chunk in mono.chunks(packet) {
            resampled.push(chunk.iter().copied()).unwrap();
        }
        resampled.finish().unwrap()
    }

    fn tone(rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect()
    }

    #[test]
    fn resampling_keeps_length_and_timing_whatever_the_packet_size() {
        for rate in [16_000, 44_100, 48_000] {
            for frames in [500, rate as usize + 337] {
                let mono = tone(rate, frames);
                let whole = resample_in_packets(&mono, rate, frames);
                let expected_len = (frames as f64 * 16_000.0 / rate as f64).ceil() as usize;
                assert_eq!(whole.len(), expected_len, "{} Hz, {} frames", rate, frames);
                for packet in [333, 4096] {
                    assert_eq!(resample_in_packets(&mono, rate, packet), whole);
                }
                // Delay trimmed: within half a sample of the 16 kHz tone.
                let reference = tone(16_000, whole.len());
                let interior = 100..whole.len().saturating_sub(100);
                let max_error = interior
                    .map(|i| (whole[i] - reference[i]).abs())
                    .fold(0.0f32, f32::max);
                assert!(max_error < 0.04, "{} Hz: error {}", rate, max_error);
            }
        }
    }

    #[test]
    fn a_file_that_is_not_audio_fails_to_decode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, "not audio at all").unwrap();
        assert!(decode_audio_file(&path).is_err());
    }

    #[test]
    fn audio_past_the_limit_is_refused_while_decoding() {
        for rate in [16_000, 48_000] {
            let mut resampled = Resampled::new(rate).unwrap();
            resampled.limit = 16_000;
            resampled
                .push(tone(rate, rate as usize).into_iter())
                .unwrap();
            let error = resampled.push(tone(rate, 4096).into_iter()).unwrap_err();
            assert!(error.is::<TooLong>(), "{rate} Hz: {error}");
        }
    }
}
