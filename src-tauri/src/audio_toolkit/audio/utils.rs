use crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE;
use anyhow::Result;
use hound::{WavReader, WavSpec, WavWriter};
use log::debug;
use std::io::{Read, Seek, Write};
use std::path::Path;

/// Normalised f32 samples of a 16-bit WAV stream.
pub fn read_wav<R: Read>(reader: R) -> Result<Vec<f32>> {
    let samples = WavReader::new(reader)?
        .into_samples::<i16>()
        .map(|s| s.map(|v| v as f32 / i16::MAX as f32))
        .collect::<Result<Vec<f32>, _>>()?;
    Ok(samples)
}

/// Number of samples in a WAV stream, from its header.
pub fn wav_sample_count<R: Read>(reader: R) -> Result<usize> {
    Ok(WavReader::new(reader)?.len() as usize)
}

/// Write `samples` as 16 kHz mono 16-bit PCM WAV to `writer`.
pub fn write_wav<W: Write + Seek>(writer: W, samples: &[f32]) -> Result<()> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: WHISPER_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = WavWriter::new(writer, spec)?;
    for sample in samples {
        writer.write_sample((sample * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Read a WAV file and return normalised f32 samples.
pub fn read_wav_samples<P: AsRef<Path>>(file_path: P) -> Result<Vec<f32>> {
    read_wav(std::io::BufReader::new(std::fs::File::open(
        file_path.as_ref(),
    )?))
}

/// Save audio samples as a WAV file
pub fn save_wav_file<P: AsRef<Path>>(file_path: P, samples: &[f32]) -> Result<()> {
    write_wav(
        std::io::BufWriter::new(std::fs::File::create(file_path.as_ref())?),
        samples,
    )?;
    debug!("Saved WAV file: {:?}", file_path.as_ref());
    Ok(())
}
