//! Pure, framework-independent math for the Edison-style trim editor.
//!
//! Kept separate from the plugin/GUI code on purpose: this is the only part
//! of the project that can be compiled and unit-tested on plain Linux (no
//! CLAP host, no GUI, no ffmpeg binary needed), so every logic bug here gets
//! caught before anyone has to run the Windows CI build.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimRange {
    /// Start of the selection, in samples, inclusive.
    pub start: usize,
    /// End of the selection, in samples, exclusive.
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimError {
    /// `end <= start`: the selection is empty or inverted.
    EmptyOrInverted,
    /// The selection reaches past the end of the audio buffer.
    OutOfBounds,
}

impl TrimRange {
    pub fn new(start: usize, end: usize, total_len: usize) -> Result<Self, TrimError> {
        if end <= start {
            return Err(TrimError::EmptyOrInverted);
        }
        if end > total_len {
            return Err(TrimError::OutOfBounds);
        }
        Ok(Self { start, end })
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clamp a range the user dragged past the buffer edges (common while
    /// scrubbing handles) instead of rejecting it outright.
    pub fn new_clamped(start: usize, end: usize, total_len: usize) -> Self {
        let start = start.min(total_len);
        let end = end.clamp(start, total_len);
        Self { start, end }
    }

    /// Convert a sample range to seconds given the source sample rate.
    pub fn to_seconds(&self, sample_rate: u32) -> (f64, f64) {
        let sr = sample_rate as f64;
        (self.start as f64 / sr, self.end as f64 / sr)
    }
}

/// Cut the selected range out of an interleaved multi-channel sample buffer.
///
/// `channels` must evenly divide `samples.len()`. Operates on frames (one
/// frame = one sample per channel), so `range` is in frames, not raw samples.
pub fn apply_trim(samples: &[f32], channels: usize, range: TrimRange) -> Vec<f32> {
    assert!(channels > 0, "channel count must be positive");
    let frame_start = range.start * channels;
    let frame_end = range.end * channels;
    samples[frame_start..frame_end.min(samples.len())].to_vec()
}

/// Number of frames in an interleaved buffer.
pub fn frame_count(samples: &[f32], channels: usize) -> usize {
    if channels == 0 {
        0
    } else {
        samples.len() / channels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_inverted_range() {
        assert_eq!(TrimRange::new(10, 5, 100), Err(TrimError::EmptyOrInverted));
        assert_eq!(TrimRange::new(5, 5, 100), Err(TrimError::EmptyOrInverted));
    }

    #[test]
    fn rejects_out_of_bounds_range() {
        assert_eq!(TrimRange::new(0, 200, 100), Err(TrimError::OutOfBounds));
    }

    #[test]
    fn accepts_valid_range() {
        let r = TrimRange::new(10, 20, 100).unwrap();
        assert_eq!(r.len(), 10);
        assert!(!r.is_empty());
    }

    #[test]
    fn clamps_past_the_edges_instead_of_panicking() {
        let r = TrimRange::new_clamped(90, 500, 100);
        assert_eq!(r, TrimRange { start: 90, end: 100 });

        // Start itself past the end: clamp start first, then end can't go
        // below the (already clamped) start.
        let r2 = TrimRange::new_clamped(500, 600, 100);
        assert_eq!(r2, TrimRange { start: 100, end: 100 });
    }

    #[test]
    fn seconds_conversion_matches_sample_rate() {
        let r = TrimRange::new(44100, 88200, 200_000).unwrap();
        let (s, e) = r.to_seconds(44100);
        assert!((s - 1.0).abs() < 1e-9);
        assert!((e - 2.0).abs() < 1e-9);
    }

    #[test]
    fn apply_trim_cuts_stereo_frames_not_raw_samples() {
        // 5 stereo frames: L/R pairs 0..5
        let samples: Vec<f32> = (0..10).map(|i| i as f32).collect();
        let range = TrimRange::new(1, 3, 5).unwrap(); // frames 1..3 => samples [2,3,4,5]
        let cut = apply_trim(&samples, 2, range);
        assert_eq!(cut, vec![2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn frame_count_divides_by_channels() {
        let samples = vec![0.0f32; 1000];
        assert_eq!(frame_count(&samples, 2), 500);
        assert_eq!(frame_count(&samples, 0), 0);
    }

    #[test]
    fn apply_trim_never_panics_on_end_past_buffer() {
        // Defensive: even if a caller builds a TrimRange by hand (not via
        // `new`/`new_clamped`) with end > total frames, apply_trim must not
        // panic — it should saturate at the buffer length.
        let samples = vec![1.0f32; 8]; // 4 stereo frames
        let bogus = TrimRange { start: 0, end: 100 };
        let cut = apply_trim(&samples, 2, bogus);
        assert_eq!(cut.len(), 8);
    }
}
