//! Bounded waveform-similarity overlap-add for the existing PCM cursor.
//!
//! The video clock advances by the selected rate. A block of sound still
//! plays at the source pitch. Pick a nearby cut that agrees with the last
//! block in **both** channels and crossfade the seam. All scratch space is
//! reserved on the control thread, never inside the mixer's sample loop.
use super::Samples;
use alloc::{boxed::Box, vec};

type Frame = [i16; 2];
// At 48 kHz, output 10 ms per hop, overlapping 4 ms. Including the ±4 ms
// search and the saved tail the per-cursor scratch space is 4,992 bytes.
const HOP: usize = 480;
const OVERLAP: usize = 192;
const SEARCH: usize = 192;
const WINDOW: usize = HOP + OVERLAP + 2 * SEARCH;

#[derive(Clone, PartialEq)]
pub(super) struct Stretch {
    scratch: Box<[Frame]>,
    start: u64,
    normal: u64,
    cursor: usize,
    left: usize,
    primed: bool,
}

impl Stretch {
    pub(super) fn new(start: u64, end: u64, normal: u64, step: u64) -> Option<Self> {
        // A short tail cannot provide even one complete matching window.
        if step == normal || end.saturating_sub(start) < (HOP + OVERLAP) as u64 * normal {
            return None;
        }
        Some(Self {
            scratch: vec![[0; 2]; WINDOW + OVERLAP].into_boxed_slice(),
            start,
            normal,
            cursor: 0,
            left: 0,
            primed: false,
        })
    }

    pub(super) fn next(
        &mut self,
        input: &mut Samples,
        at: u64,
        end: u64,
        step: u64,
    ) -> Option<Frame> {
        if self.left == 0 {
            self.refill(input, at, end, step)?;
        }
        let frame = self.scratch[self.cursor];
        self.cursor += 1;
        self.left -= 1;
        Some(frame)
    }

    fn refill(&mut self, input: &mut Samples, at: u64, end: u64, step: u64) -> Option<()> {
        let pending = (end - at).div_ceil(step);
        let count = pending.min(HOP as u64) as usize;
        let more = pending > HOP as u64;
        let need = count + if more { OVERLAP } else { 0 };
        // Keep the final (possibly shortened) grain within the available
        // source. Never sample before a seek or beyond a stream boundary.
        let latest = end - need as u64 * self.normal;
        let target = at.min(latest);
        let radius = if self.primed {
            SEARCH as u64 * self.normal
        } else {
            0
        };
        let begin = target.saturating_sub(radius).max(self.start);
        let center = ((target - begin) / self.normal) as usize;
        let last = (((target + radius).min(latest) - begin) / self.normal) as usize;
        let (window, tail) = self.scratch.split_at_mut(WINDOW);
        let mut phase = begin;
        for frame in &mut window[..last + need] {
            *frame = input.sample(phase)?;
            phase += self.normal;
        }
        let mut offset = center;
        if self.primed {
            let overlap = count.min(OVERLAP);
            let old = &tail[..overlap];
            if overlap >= 24 {
                offset = align(old, window, center, last);
            }
            let divisor = (overlap + 1) as i32;
            for (i, (a, b)) in old.iter().zip(&mut window[offset..]).enumerate() {
                let weight = (i + 1) as i32;
                for ch in 0..2 {
                    let first = i32::from(a[ch]);
                    b[ch] = (first + (i32::from(b[ch]) - first) * weight / divisor) as i16;
                }
            }
        }
        if more {
            tail.copy_from_slice(&window[offset + count..offset + need]);
        }
        self.cursor = offset;
        self.left = count;
        self.primed = true;
        Some(())
    }
}

// Minimize the squared error of the overlapping samples, coarse to fine.
// A shared offset retains stereo phase. Prefer the nominal cut on silence.
fn align(old: &[Frame], samples: &[Frame], center: usize, last: usize) -> usize {
    let cost = |at: usize, stride: usize, limit: u64| {
        let mut sum = 0;
        for i in (0..old.len()).step_by(stride) {
            for ch in 0..2 {
                let diff = (i32::from(old[i][ch]) - i32::from(samples[at + i][ch])) >> 2;
                sum += (diff * diff) as u64;
            }
            if sum >= limit {
                break;
            }
        }
        sum
    };
    let mut best = center;
    let mut error = cost(center, 8, u64::MAX);
    if error == 0 {
        return center;
    }
    for candidate in (0..=last).step_by(8) {
        let score = cost(candidate, 8, error);
        if score < error {
            best = candidate;
            error = score;
        }
    }
    error = cost(best, 3, u64::MAX);
    for candidate in best.saturating_sub(7)..=(best + 7).min(last) {
        let score = cost(candidate, 3, error);
        if score < error {
            best = candidate;
            error = score;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::video::{Movie, SPEEDS, avi::DEMO, pcm::RATE};
    use alloc::borrow::Cow;

    #[test]
    fn all_quarter_rates_preserve_the_existing_reference_pitch_and_duration() {
        let movie = Movie::parse(Cow::Borrowed(DEMO)).unwrap();
        // The second second of Spiral is the reference used by the Plyr
        // AC97 capture. Compare the number of positive crossings per second
        // of output to the original, without generating a test tone.
        let measure = |speed: f64, preserve: bool| {
            let mut track = movie.playback_track(1., speed, preserve).unwrap();
            assert_eq!(track.stretch.is_some(), preserve && speed != 1.);
            let count = (RATE as f64 / speed) as u64;
            let mut last = 0;
            let mut up = 0;
            for _ in 0..count {
                let [a, b] = track.next_sample().unwrap();
                assert_eq!(a, b);
                if last < 0 && a >= 0 {
                    up += 1;
                }
                last = a;
            }
            f64::from(up) * RATE as f64 / count as f64
        };
        let reference = measure(1., true);
        assert!(reference > 350. && reference < 500.);
        assert!((measure(1.25, false) / reference - 1.25).abs() < 0.03);
        for speed in SPEEDS {
            let frequency = measure(speed, true);
            assert!(
                (frequency / reference - 1.).abs() < 0.035,
                "{speed}x: {frequency} against {reference}"
            );
            let mut tail = movie.playback_track(3.875, speed, true).unwrap();
            let samples = core::iter::from_fn(|| tail.next_sample()).count();
            assert_eq!(samples, 24000_usize.div_ceil((speed * 4.) as usize));
        }
    }

    #[test]
    fn tail_below_one_window_never_rewinds_and_a_revoked_cursor_stays_silent() {
        let movie = Movie::parse(Cow::Borrowed(DEMO)).unwrap();
        let mut short = movie.playback_track(3.999, 0.75, true).unwrap();
        assert!(short.stretch.is_none());
        assert!((63..=65).contains(&core::iter::from_fn(|| short.next_sample()).count()));
        let mut track = movie.playback_track(1.5, 1.25, true).unwrap();
        let mut original = movie.track(1.5, 1.).unwrap();
        for _ in 0..HOP {
            assert_eq!(track.next_sample(), original.next_sample());
        }
        let volume = track.attach(0);
        assert_eq!(track.next_sample(), Some([0, 0]));
        volume.volume(100);
        assert!(track.next_sample().is_some());
        drop(volume);
        assert!(track.next_sample().is_none());
    }

    #[test]
    fn stereo_alignment_uses_both_channels_and_does_not_drift_over_silence() {
        let silent = [[0, 0]; WINDOW];
        assert_eq!(
            align(&silent[..OVERLAP], &silent, SEARCH, 2 * SEARCH),
            SEARCH
        );
        // A single marker solely in the right channel selects the joint cut.
        let mut data = silent;
        data[32][1] = i16::MIN;
        let mut previous = [[0, 0]; OVERLAP];
        previous[16][1] = i16::MIN;
        assert_eq!(align(&previous, &data, SEARCH, 2 * SEARCH), 16);
    }
}
