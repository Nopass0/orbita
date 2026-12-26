//! A single monotonic clock drives each transition. No frame-count time.
use super::design::{FOCUS, TRACK};
/// Snapshot of the two-page composition at a given timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// New page contribution from 0 to 256.
    pub opacity: u16,
    /// Signed offset of the entering page at reference scale.
    pub dx: i32,
    /// True when one can discard the previous page.
    pub complete: bool,
}
/// The first frame uses the actual displayed buffer as its source, also
/// when the user navigates backwards during another transition.
#[derive(Clone, Copy, Debug)]
pub struct Animation {
    start: u64,
    duration: u64,
    direction: i32,
}
impl Animation {
    /// Each line belongs to exactly one page. A slight vertical delay lets
    /// the next title appear before the last outgoing action has faded,
    /// while unrelated labels can never be superimposed.
    pub(super) fn body(&self, now: u64, y: f32) -> Option<(bool, f32, u32)> {
        if self.direction == 0 || self.duration == 0 {
            return None;
        }
        let t = (now.saturating_sub(self.start) as f32 / self.duration as f32).clamp(0., 1.);
        let phase = if self.direction > 0 { y } else { 1. - y };
        let t = ((t - 0.19 * phase.clamp(0., 1.)) / 0.81).clamp(0., 1.);
        let incoming = t >= 0.36;
        let k = if incoming {
            (t - 0.36) / 0.64
        } else {
            1. - t / 0.36
        };
        let alpha = k * k * (3. - 2. * k);
        let displacement = if incoming {
            18. * (1. - k) * (1. - k)
        } else {
            -11. * (1. - alpha)
        };
        Some((
            incoming,
            displacement * self.direction as f32,
            (256. * alpha + 0.5) as u32,
        ))
    }
    /// Timestamp in microseconds. Respect the reduced-motion setting from frame 1.
    pub fn new(now: u64, back: bool, reduced: bool) -> Self {
        Self {
            start: now,
            duration: if reduced { 0 } else { TRACK },
            direction: if back { -1 } else { 1 },
        }
    }
    pub(super) fn focus(now: u64) -> Self {
        Self {
            start: now,
            duration: FOCUS,
            direction: 0,
        }
    }

    /// Smooth pursuit with a bounded first derivative and no overshoot.
    /// Long pauses skip directly to their chronological position.
    pub fn sample(&self, now: u64) -> Sample {
        let elapsed = now.saturating_sub(self.start);
        if elapsed >= self.duration {
            return Sample {
                opacity: 256,
                dx: 0,
                complete: true,
            };
        }
        let t = elapsed as f32 / self.duration as f32;
        let r = 1. - t;
        let rest = r * r * r * (1. + 3. * t);
        Sample {
            opacity: (256. * (1. - rest) + 0.5) as u16,
            dx: ((24. * rest + 0.5) as i32) * self.direction,
            complete: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_line_never_blends_two_text_blocks() {
        for back in [false, true] {
            let anim = Animation::new(4, back, false);
            for position in [0., 0.25, 0.5, 0.75, 1.] {
                assert_eq!(anim.body(4, position), Some((false, 0., 256)));
                assert_eq!(anim.body(4 + TRACK, position), Some((true, 0., 256)));
                let mut has_entered = false;
                let mut last = 256;
                for frame in 0..=240 {
                    let (new, _, alpha) = anim.body(4 + TRACK * frame / 240, position).unwrap();
                    assert!(alpha <= 256);
                    if new && !has_entered {
                        assert!(last <= 1 && alpha <= 1)
                    }
                    if new == has_entered {
                        assert!(if new { alpha >= last } else { alpha <= last })
                    }
                    assert!(!has_entered || new);
                    has_entered = new;
                    last = alpha;
                }
            }
        }
        assert!(Animation::focus(4).body(30, 0.2).is_none());
    }
    #[test]
    fn no_frame_dependency_reverse_skip_and_reduced_motion() {
        let anim = Animation::new(19, false, false);
        assert_eq!(
            anim.sample(0),
            Sample {
                opacity: 0,
                dx: 24,
                complete: false
            }
        );
        let mut prev = anim.sample(19);
        for frame in 1..=60 {
            let next = anim.sample(19 + 5000 * frame);
            assert!(next.dx <= prev.dx && next.opacity >= prev.opacity && next.opacity <= 256);
            assert!(prev.dx - next.dx <= 1);
            prev = next;
        }
        assert!(prev.complete);
        assert_eq!(anim.sample(u64::MAX), prev);
        assert_eq!(Animation::new(19, false, true).sample(19), prev);
        assert_eq!(
            Animation::new(19, true, false).sample(150019).dx,
            -anim.sample(150019).dx
        );
    }
}
