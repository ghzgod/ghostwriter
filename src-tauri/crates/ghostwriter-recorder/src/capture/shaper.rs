//! Rate conversion and fixed-size chunking for the delivery thread.

use std::fmt;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Fft, FixedSync, Indexing, ResampleError, Resampler, ResamplerConstructionError, WindowFunction,
};

const BLOCK: usize = 1024;
const MAX_FLUSH_ROUNDS: usize = 8;

#[derive(Debug)]
pub(crate) enum ShapeError {
    Convert(ResampleError),
    ShortTail { wanted: usize, got: usize },
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShapeError::Convert(e) => write!(f, "resampler error: {e}"),
            ShapeError::ShortTail { wanted, got } => {
                write!(
                    f,
                    "resampler tail incomplete: {got} of {wanted} frames emerged"
                )
            }
        }
    }
}

impl From<ResampleError> for ShapeError {
    fn from(e: ResampleError) -> Self {
        ShapeError::Convert(e)
    }
}

/// Cuts a frame stream into equal chunks; only the last one is padded.
struct Chunker {
    width: usize,
    chunk_frames: usize,
    held: Vec<f32>,
}

impl Chunker {
    fn new(width: usize, chunk_frames: usize) -> Self {
        Self {
            width,
            chunk_frames,
            held: Vec::with_capacity(chunk_frames * width),
        }
    }

    fn feed(&mut self, mut data: &[f32], out: &mut impl FnMut(&[f32], usize)) {
        let full = self.chunk_frames * self.width;
        while !data.is_empty() {
            let n = (full - self.held.len()).min(data.len());
            let (now, later) = data.split_at(n);
            self.held.extend_from_slice(now);
            data = later;
            if self.held.len() == full {
                out(&self.held, self.chunk_frames);
                self.held.clear();
            }
        }
    }

    fn pad_out(&mut self, out: &mut impl FnMut(&[f32], usize)) {
        if self.held.is_empty() {
            return;
        }
        let real = self.held.len() / self.width;
        self.held.resize(self.chunk_frames * self.width, 0.0);
        out(&self.held, real);
        self.held.clear();
    }
}

/// Block-wise FFT conversion with delay bookkeeping.
struct Converter {
    fft: Fft<f32>,
    width: usize,
    in_hz: usize,
    out_hz: usize,
    waiting: Vec<f32>,
    scratch: Vec<f32>,
    consumed: usize,
    produced: usize,
}

impl Converter {
    fn build(
        in_hz: usize,
        out_hz: usize,
        width: usize,
    ) -> Result<Self, ResamplerConstructionError> {
        let fft = Fft::<f32>::new_custom(
            in_hz,
            out_hz,
            BLOCK,
            1,
            width,
            WindowFunction::BlackmanHarris2,
            FixedSync::Input,
        )?;
        let cap = fft.output_frames_max();
        Ok(Self {
            fft,
            width,
            in_hz,
            out_hz,
            waiting: Vec::with_capacity(BLOCK * width),
            scratch: vec![0.0; cap * width],
            consumed: 0,
            produced: 0,
        })
    }

    /// Converts whatever is waiting (zero-padded to a block); returns frames.
    fn run_block(&mut self) -> Result<usize, ResampleError> {
        let w = self.width;
        let have = self.waiting.len() / w;
        let room = self.scratch.len() / w;
        let hint = Indexing::new().partial_len(have);
        let src = InterleavedSlice::new(&self.waiting, w, have).unwrap();
        let mut dst = InterleavedSlice::new_mut(&mut self.scratch, w, room).unwrap();
        let outcome = self.fft.process_into_buffer(&src, &mut dst, Some(&hint));
        self.waiting.clear();
        outcome.map(|(_, produced)| produced)
    }

    fn feed(&mut self, mut data: &[f32], out: &mut impl FnMut(&[f32])) -> Result<(), ShapeError> {
        self.consumed += data.len() / self.width;
        let full = BLOCK * self.width;
        while !data.is_empty() {
            let n = (full - self.waiting.len()).min(data.len());
            let (now, later) = data.split_at(n);
            self.waiting.extend_from_slice(now);
            data = later;
            if self.waiting.len() == full {
                let frames = self.run_block()?;
                self.produced += frames;
                out(&self.scratch[..frames * self.width]);
            }
        }
        Ok(())
    }

    fn flush(&mut self, out: &mut impl FnMut(&[f32])) -> Result<(), ShapeError> {
        if self.consumed == 0 {
            return Ok(());
        }
        let wanted = self.consumed * self.out_hz / self.in_hz + self.fft.output_delay();
        let mut rounds = 0;
        let mut first = !self.waiting.is_empty();
        while first || (self.produced < wanted && rounds < MAX_FLUSH_ROUNDS) {
            if !first {
                rounds += 1;
            }
            first = false;
            let frames = self.run_block()?;
            let keep = wanted.saturating_sub(self.produced).min(frames);
            self.produced += keep;
            out(&self.scratch[..keep * self.width]);
        }
        if self.produced < wanted {
            return Err(ShapeError::ShortTail {
                wanted,
                got: self.produced,
            });
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.waiting.clear();
        self.consumed = 0;
        self.produced = 0;
        self.fft.reset();
    }
}

/// Device-rate frames in; fixed-size chunks at the output rate out.
pub(crate) struct Shaper {
    converter: Option<Converter>,
    chunker: Chunker,
}

impl Shaper {
    pub fn new(
        in_hz: usize,
        out_hz: usize,
        chunk_frames: usize,
        width: usize,
    ) -> Result<Self, ResamplerConstructionError> {
        assert!(chunk_frames > 0 && width > 0, "empty chunk or frame");
        let converter = (in_hz != out_hz)
            .then(|| Converter::build(in_hz, out_hz, width))
            .transpose()?;
        Ok(Self {
            converter,
            chunker: Chunker::new(width, chunk_frames),
        })
    }

    pub fn push(
        &mut self,
        data: &[f32],
        mut emit: impl FnMut(&[f32], usize),
    ) -> Result<(), ShapeError> {
        let chunker = &mut self.chunker;
        match self.converter.as_mut() {
            None => {
                chunker.feed(data, &mut emit);
                Ok(())
            }
            Some(c) => c.feed(data, &mut |frames| chunker.feed(frames, &mut emit)),
        }
    }

    /// Drains the converter's tail, then the padded last chunk. The padded
    /// chunk goes out even when the tail fails.
    pub fn finish(&mut self, mut emit: impl FnMut(&[f32], usize)) -> Result<(), ShapeError> {
        let chunker = &mut self.chunker;
        let tail = match self.converter.as_mut() {
            None => Ok(()),
            Some(c) => c.flush(&mut |frames| chunker.feed(frames, &mut emit)),
        };
        self.chunker.pad_out(&mut emit);
        tail
    }

    pub fn reset(&mut self) {
        self.chunker.held.clear();
        if let Some(c) = self.converter.as_mut() {
            c.reset();
        }
    }
}
