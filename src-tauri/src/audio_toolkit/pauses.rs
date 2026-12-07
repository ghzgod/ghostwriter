//! Caps the silence inside speech before a decode.
//!
//! The recorder's VAD keeps up to roughly 900 ms of silence in each pause.
//! Measured on Parakeet, a long pause inside a sentence makes the model write
//! a false period there; with interior pauses shortened to 250 ms it writes a
//! comma instead and still keeps real sentence breaks. 150 and 200 ms merged
//! real sentences. The cap is applied to a copy right before each decode, so
//! the recording keeps its real pauses (live chunking cuts at them).

/// The longest pause, in milliseconds, a decode sees inside speech.
pub const MAX_PAUSE_MS: u64 = 250;

/// A frame with a speech probability below this counts as silent (the same
/// idea as the chunker's negative threshold: 0.5 minus 0.15).
pub const SILENT_P: f32 = 0.35;

/// Shortens every interior pause of `pcm` longer than `max_pause_samples` to
/// exactly that length, keeping the first half right after the speech and the
/// rest right before the next speech. Leading and trailing silence, short
/// pauses, and samples past the last whole frame are left as they are.
///
/// `probs` holds one Silero speech probability per whole frame from the start
/// of `pcm`. Returns `None` when nothing was shortened.
pub fn cap_pauses(
    pcm: &[f32],
    probs: &[f32],
    frame_samples: usize,
    max_pause_samples: usize,
) -> Option<Vec<f32>> {
    cap_pauses_counted(pcm, probs, frame_samples, max_pause_samples).map(|(out, _)| out)
}

/// [`cap_pauses`] plus how many pauses it shortened.
pub fn cap_pauses_counted(
    pcm: &[f32],
    probs: &[f32],
    frame_samples: usize,
    max_pause_samples: usize,
) -> Option<(Vec<f32>, usize)> {
    if frame_samples == 0 {
        return None;
    }
    let frames = probs.len().min(pcm.len() / frame_samples);
    let silent = |i: usize| probs[i] < SILENT_P;
    let first_speech = (0..frames).find(|&i| !silent(i))?;
    let last_speech = (0..frames).rev().find(|&i| !silent(i))?;

    let mut out: Vec<f32> = Vec::with_capacity(pcm.len());
    let mut capped = 0usize;
    let mut copied = 0; // samples of pcm already handled
    let mut i = first_speech;
    while i <= last_speech {
        if !silent(i) {
            i += 1;
            continue;
        }
        let start = i;
        while silent(i) {
            i += 1;
        }
        // Frames start..i are silent; speech lies on both sides.
        let run_start = start * frame_samples;
        let run_end = i * frame_samples;
        if run_end - run_start > max_pause_samples {
            let head = max_pause_samples / 2;
            let tail = max_pause_samples - head;
            out.extend_from_slice(&pcm[copied..run_start + head]);
            out.extend_from_slice(&pcm[run_end - tail..run_end]);
            copied = run_end;
            capped += 1;
        }
    }
    if capped == 0 {
        return None;
    }
    out.extend_from_slice(&pcm[copied..]);
    Some((out, capped))
}

/// `pcm` with the silence at its start cut to at most `keep_start` samples and
/// the silence at its end to at most `keep_end`, dropping from the outer side.
/// Used where two pieces of one recording are decoded as one: the silence
/// between them is then shortened like any other pause inside speech.
///
/// `probs` is one speech probability per whole frame from the start of `pcm`.
pub fn trim_edge_silence(
    pcm: &[f32],
    probs: &[f32],
    frame_samples: usize,
    keep_start: usize,
    keep_end: usize,
) -> Vec<f32> {
    let frames = probs.len().min(pcm.len() / frame_samples.max(1));
    let silent = |i: usize| probs[i] < SILENT_P;
    let lead = (0..frames).take_while(|&i| silent(i)).count();
    if lead == frames {
        return pcm.to_vec();
    }
    let trail = (0..frames).rev().take_while(|&i| silent(i)).count();
    let from = (lead * frame_samples).saturating_sub(keep_start);
    // Samples past the last whole frame stay with the end.
    let to = pcm.len() - (trail * frame_samples).saturating_sub(keep_end);
    pcm[from..to.max(from)].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: usize = 10;

    /// Frame `i` filled with `i + 1` so order and identity are checkable.
    fn pcm_of(frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| std::iter::repeat_n((i + 1) as f32, F))
            .collect()
    }

    fn probs(pattern: &str) -> Vec<f32> {
        pattern
            .chars()
            .map(|c| if c == 'S' { 0.9 } else { 0.0 })
            .collect()
    }

    #[test]
    fn long_interior_pause_is_capped_and_split() {
        // S, 8 silent frames (80 samples), S; cap 20 -> 10 + 10.
        let p = probs("SSXXXXXXXXSS");
        let pcm = pcm_of(p.len());
        let out = cap_pauses(&pcm, &p, F, 20).unwrap();
        assert_eq!(out.len(), pcm.len() - 60);
        let mut expect: Vec<f32> = pcm[..20 + 10].to_vec();
        expect.extend_from_slice(&pcm[10 * F - 10..]);
        assert_eq!(out, expect);
    }

    #[test]
    fn odd_cap_rounds_first_half_down() {
        let p = probs("SXXXXXS");
        let pcm = pcm_of(p.len());
        let out = cap_pauses(&pcm, &p, F, 7).unwrap();
        assert_eq!(out.len(), 20 + 7);
        // 3 samples of frame 2 after the speech, 4 samples before frame 7.
        assert_eq!(&out[10..13], &[2.0; 3]);
        assert_eq!(&out[13..17], &[6.0; 4]);
    }

    #[test]
    fn short_pause_untouched() {
        let p = probs("SSXXSS");
        let pcm = pcm_of(p.len());
        assert!(cap_pauses(&pcm, &p, F, 20).is_none());
        assert!(cap_pauses(&pcm, &p, F, 25).is_none());
    }

    #[test]
    fn leading_and_trailing_silence_untouched() {
        let p = probs("XXXXXXXSSXXXXXXX");
        let pcm = pcm_of(p.len());
        assert!(cap_pauses(&pcm, &p, F, 20).is_none());
    }

    #[test]
    fn two_long_pauses_both_capped() {
        let p = probs("XXSXXXXXSXXXXXSXX");
        let pcm = pcm_of(p.len());
        let out = cap_pauses(&pcm, &p, F, 20).unwrap();
        // Each 50-sample pause becomes 20.
        assert_eq!(out.len(), pcm.len() - 60);
        // Leading (2 frames) and trailing (2 frames) kept whole.
        assert_eq!(&out[..20], &pcm[..20]);
        assert_eq!(&out[out.len() - 20..], &pcm[pcm.len() - 20..]);
    }

    #[test]
    fn partial_trailing_samples_kept() {
        let p = probs("SXXXXXS");
        let mut pcm = pcm_of(p.len());
        pcm.extend_from_slice(&[99.0; 4]);
        let out = cap_pauses(&pcm, &p, F, 20).unwrap();
        assert_eq!(&out[out.len() - 4..], &[99.0; 4]);
        assert_eq!(out.len(), pcm.len() - 30);
    }

    #[test]
    fn speech_samples_identical_and_in_order() {
        let p = probs("SSXXXXXXSSXXXXXXXXS");
        let pcm = pcm_of(p.len());
        let out = cap_pauses(&pcm, &p, F, 20).unwrap();
        // Speech frames (value i+1) appear in order, each as 10 equal samples.
        let want: Vec<f32> = [0usize, 1, 8, 9, 18]
            .iter()
            .flat_map(|&i| vec![(i + 1) as f32; F])
            .collect();
        let got: Vec<f32> = out
            .iter()
            .copied()
            .filter(|v| [1.0, 2.0, 9.0, 10.0, 19.0].contains(v))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn all_silent_or_empty_is_none() {
        assert!(cap_pauses(&[], &[], F, 20).is_none());
        let p = probs("XXXXXX");
        assert!(cap_pauses(&pcm_of(6), &p, F, 20).is_none());
    }
}

#[cfg(test)]
mod edge_tests {
    use super::*;

    #[test]
    fn edge_silence_is_cut_from_the_outside() {
        // 10 frames of 4 samples: 4 silent, 3 speech, 3 silent.
        let pcm: Vec<f32> = (0..40).map(|i| i as f32).collect();
        let probs = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let out = trim_edge_silence(&pcm, &probs, 4, 4, 4);
        // 12 of the leading 16 and 8 of the trailing 12 samples are dropped.
        assert_eq!(out.first(), Some(&12.0));
        assert_eq!(out.last(), Some(&31.0));
        assert_eq!(out.len(), 20);
        // Short enough already: untouched. All silent: untouched.
        assert_eq!(trim_edge_silence(&pcm, &probs, 4, 100, 100), pcm);
        assert_eq!(trim_edge_silence(&pcm, &[0.0; 10], 4, 0, 0), pcm);
    }
}
