//! In-memory feedback sounds.
//!
//! A sound is decoded once, converted to the open stream's sample rate and
//! channel count, and played from memory. Decoding and resampling inside the
//! output callback can miss the callback's deadline, which is audible as a
//! crackle. A sound that is still playing when the next one starts is faded
//! out over [`FADE_MS`] instead of cut, so two sounds never sum past full
//! scale and the cut never steps.

use rodio::source::UniformSourceIterator;
use rodio::{ChannelCount, Decoder, Sample, SampleRate, Source};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// How long a sound that is being replaced takes to fade to silence.
pub const FADE_MS: u32 = 15;

/// Converts 16 kHz mono recording samples into interleaved samples at the
/// given format, for playing a clip straight from memory.
pub fn clip_to_pcm(
    samples: Vec<f32>,
    channels: ChannelCount,
    sample_rate: SampleRate,
) -> Arc<[Sample]> {
    let source = rodio::buffer::SamplesBuffer::new(
        ChannelCount::new(1).expect("one channel"),
        SampleRate::new(16_000).expect("16 kHz"),
        samples,
    );
    let out: Vec<Sample> = UniformSourceIterator::new(source, channels, sample_rate).collect();
    out.into()
}

/// Decodes a sound file into interleaved samples at the given format.
pub fn decode_to_pcm(
    path: &Path,
    channels: ChannelCount,
    sample_rate: SampleRate,
) -> Result<Arc<[Sample]>, Box<dyn std::error::Error>> {
    let decoder = Decoder::try_from(BufReader::new(File::open(path)?))?;
    let samples: Vec<Sample> = UniformSourceIterator::new(decoder, channels, sample_rate).collect();
    Ok(samples.into())
}

/// One sound played from memory, with a flag that fades it out and ends it.
pub struct FeedbackSource {
    data: Arc<[Sample]>,
    pos: usize,
    channels: ChannelCount,
    sample_rate: SampleRate,
    fade: Arc<AtomicBool>,
    fade_frames: u32,
    /// Frames of the fade played so far, once the fade has begun.
    fade_pos: Option<u32>,
}

impl FeedbackSource {
    pub fn new(
        data: Arc<[Sample]>,
        channels: ChannelCount,
        sample_rate: SampleRate,
        fade: Arc<AtomicBool>,
    ) -> Self {
        let fade_frames = (sample_rate.get() / 1000 * FADE_MS).max(1);
        Self {
            data,
            pos: 0,
            channels,
            sample_rate,
            fade,
            fade_frames,
            fade_pos: None,
        }
    }
}

impl Iterator for FeedbackSource {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let sample = *self.data.get(self.pos)?;
        let channels = self.channels.get() as usize;
        let last_of_frame = self.pos % channels == channels - 1;
        // The fade starts on a frame boundary so every channel ramps together.
        if self.fade_pos.is_none()
            && self.pos.is_multiple_of(channels)
            && self.fade.load(Ordering::Relaxed)
        {
            self.fade_pos = Some(0);
        }
        let gain = match self.fade_pos {
            Some(frame) if frame >= self.fade_frames => return None,
            Some(frame) => 1.0 - frame as Sample / self.fade_frames as Sample,
            None => 1.0,
        };
        if last_of_frame {
            if let Some(frame) = self.fade_pos.as_mut() {
                *frame += 1;
            }
        }
        self.pos += 1;
        Some(sample * gain)
    }
}

impl Source for FeedbackSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZero;

    fn source(len_frames: usize, rate: u32) -> (FeedbackSource, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(false));
        let data: Vec<Sample> = vec![0.8; len_frames * 2];
        let source = FeedbackSource::new(
            data.into(),
            NonZero::new(2).unwrap(),
            NonZero::new(rate).unwrap(),
            flag.clone(),
        );
        (source, flag)
    }

    #[test]
    fn plays_whole_buffer_unfaded() {
        let (source, _) = source(1000, 48000);
        let out: Vec<_> = source.collect();
        assert_eq!(out.len(), 2000);
        assert!(out.iter().all(|s| *s == 0.8));
    }

    #[test]
    fn fade_ramps_without_steps_and_ends_at_silence() {
        let (mut source, flag) = source(48000, 48000);
        let mut out = Vec::new();
        for _ in 0..1000 {
            out.push(source.next().unwrap());
        }
        flag.store(true, Ordering::Relaxed);
        out.extend(source);
        let fade_frames = 48 * FADE_MS as usize;
        assert_eq!(out.len(), 1000 + fade_frames * 2);
        let max_step = out
            .windows(2)
            .step_by(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        // One frame of the ramp is 0.8 / 720, far below an audible click.
        assert!(max_step < 0.002, "step {max_step}");
        assert!(out.last().unwrap().abs() < 0.002);
        // Left and right ramp together.
        let tail = &out[1000..];
        assert!(tail.chunks(2).all(|f| f[0] == f[1]));
    }
}
