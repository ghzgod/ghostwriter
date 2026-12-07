/// One fixed-size block of interleaved audio.
#[derive(Debug, Clone, Copy)]
pub struct AudioChunk<'a> {
    pub sample_rate: u32,
    pub channels: u16,
    /// `frames_per_chunk * channels` samples, interleaved.
    pub samples: &'a [f32],
    /// Real frames; less than a full chunk only in the last one, whose
    /// remainder is zero padding.
    pub valid_frames: usize,
}

impl<'a> AudioChunk<'a> {
    /// The samples that are real audio, padding cut off.
    fn real_part(&self) -> &'a [f32] {
        let end = usize::from(self.channels) * self.valid_frames;
        &self.samples[..end.min(self.samples.len())]
    }

    /// All real samples are exactly zero, typical of a muted or denied mic.
    pub fn is_digital_silence(&self) -> bool {
        quiet::all_zero(self.real_part())
    }
}

mod quiet {
    pub fn all_zero(run: &[f32]) -> bool {
        run.iter().copied().fold(true, |quiet, x| quiet && x == 0.0)
    }
}

/// Receives a recording's audio on the delivery thread.
///
/// Return quickly: a slow sink makes the ring drop frames, and one that
/// never returns fails the recorder with `SinkStalled` and is lost. A
/// panic ends the recording as `SinkPanicked` (requires unwinding panics);
/// `Recorder::stop` returns the sink either way. The first call of a
/// recording shows audio is flowing.
pub trait Sink: Send + 'static {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>);
}

impl<T> Sink for Box<T>
where
    T: Sink + ?Sized,
{
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        T::process_chunk(self.as_mut(), chunk);
    }
}

/// Keeps a recording's real samples (no padding) in memory.
#[derive(Debug, Default)]
pub struct CollectingSink {
    pcm: Vec<f32>,
}

impl CollectingSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_samples(self) -> Vec<f32> {
        self.pcm
    }
}

impl Sink for CollectingSink {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        self.pcm.extend_from_slice(chunk.real_part());
    }
}
