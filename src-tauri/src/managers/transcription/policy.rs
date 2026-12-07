//! Picks how audio is decoded. The model's traits and one user setting are
//! the only inputs; every caller asks here instead of repeating the rules.

use crate::engine_supervisor::LoadedInfo;

/// The two model facts that steer decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelTraits {
    /// Accurate over audio longer than its native window in one run; for now
    /// that means whisper.
    pub long_form: bool,
    /// Accepts audio incrementally, while the recording is still going.
    pub streaming: bool,
}

impl ModelTraits {
    /// Taken from the loaded model, which is more trustworthy than the
    /// registry's copy.
    pub fn of(info: &LoadedInfo) -> Self {
        let LoadedInfo {
            supports_long_form: long_form,
            capabilities,
            ..
        } = info;
        Self {
            long_form: *long_form,
            streaming: capabilities.supports_streaming,
        }
    }
}

/// How a recording is handled before it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveDecode {
    /// The model eats the audio live.
    Stream,
    /// Cut at pauses, with each piece decoded once its end is certain.
    Chunked,
    /// No live work; everything waits for the batch decode.
    None,
}

/// How a finished clip is handled: a recording lacking a live result, a
/// history entry redone, or a file given on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchDecode {
    /// Cut at pauses into pieces near 30 s, decoded in sequence. Clips of up
    /// to 40 s remain one piece.
    Chunked,
    /// One run across the whole clip.
    Whole,
}

/// Streaming models handle long audio themselves and always stream. Others
/// gain from live chunking regardless of long-form ability: cuts fall on
/// pauses, losing nothing, and at stop only the last piece is left to decode.
pub fn live_decode(model: ModelTraits, long_form_chunking: bool) -> LiveDecode {
    if model.streaming {
        return LiveDecode::Stream;
    }
    if long_form_chunking {
        LiveDecode::Chunked
    } else {
        LiveDecode::None
    }
}

/// As [`live_decode`], but streaming and long-form models keep taking the
/// clip in one go, the way they did before chunking existed; only a short
/// window model needs pieces.
pub fn batch_decode(model: ModelTraits, long_form_chunking: bool) -> BatchDecode {
    match (long_form_chunking, model.streaming || model.long_form) {
        (true, false) => BatchDecode::Chunked,
        _ => BatchDecode::Whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traits(streaming: bool, long_form: bool) -> ModelTraits {
        ModelTraits {
            streaming,
            long_form,
        }
    }

    #[test]
    fn every_trait_and_setting_combination() {
        use BatchDecode::{Chunked as Pieces, Whole};
        use LiveDecode::{Chunked, None as Idle, Stream};
        // (streaming, long_form, chunking setting) -> (live, batch)
        let table = [
            ((false, false, false), (Idle, Whole)),
            ((false, false, true), (Chunked, Pieces)),
            ((false, true, false), (Idle, Whole)),
            ((false, true, true), (Chunked, Whole)),
            ((true, false, false), (Stream, Whole)),
            ((true, false, true), (Stream, Whole)),
            ((true, true, false), (Stream, Whole)),
            ((true, true, true), (Stream, Whole)),
        ];
        for ((streaming, long_form, chunking), (live, batch)) in table {
            let model = traits(streaming, long_form);
            assert_eq!(
                live_decode(model, chunking),
                live,
                "live {model:?} {chunking}"
            );
            assert_eq!(
                batch_decode(model, chunking),
                batch,
                "batch {model:?} {chunking}"
            );
        }
    }
}
