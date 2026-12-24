//! One extra buffer during a wallpaper change. Static frames pay no blending
//! cost. The target is prepared once, including the small frosted image used
//! by the software compositor. Guest DMA buffers keep their original address.
use alloc::{sync::Arc, vec::Vec};

/// A transition to a fully rasterized image. The current image is owned by
/// the caller. Replacing a pending goal starts from the displayed pixels.
#[derive(Default)]
pub struct Dissolve {
    goal: Option<Arc<Vec<u32>>>,
    amount: u16,
}

impl Dissolve {
    /// Accept the next image by move. Repeated changes discard stale goals.
    pub fn begin(&mut self, pixels: Vec<u32>) {
        self.begin_shared(Arc::new(pixels));
    }

    /// Accept a decoded image without copying its immutable storage.
    pub(super) fn begin_shared(&mut self, pixels: Arc<Vec<u32>>) {
        self.goal = Some(pixels);
        self.amount = 0;
    }

    /// Drop pending pixels on resize or an ownership change.
    pub fn discard(&mut self) {
        *self = Self::default();
    }

    /// Whether a partial dissolve still owns a destination image.
    pub fn active(&self) -> bool {
        self.goal.is_some()
    }

    // A desktop, its inactive theme and a decoded source may share the
    // same pixels. Copy the current frame only when a partial blend must
    // overwrite a shared source. At completion install the new Arc itself.
    pub(super) fn advance_shared(&mut self, live: &mut Arc<Vec<u32>>, fraction: Option<u16>) -> bool {
        let Some(goal) = &self.goal else { return false };
        if live.is_empty() || goal.len() != live.len() {
            self.discard();
            return false;
        }
        let next = fraction.unwrap_or(256).min(256);
        if next <= self.amount { return false; }
        if next < 256 {
            if Arc::get_mut(live).is_none() {
                let mut private = Vec::new();
                if private.try_reserve_exact(live.len()).is_ok() {
                    private.extend_from_slice(live);
                    *live = Arc::new(private);
                }
            }
            if let Some(pixels) = Arc::get_mut(live) {
                return self.advance(pixels, Some(next));
            }
            // A failed optional allocation degrades to an instant change.
        }
        *live = self.goal.take().expect("active goal");
        self.amount = 0;
        true
    }

    /// Advance to a 0..256 fraction of the transition. A missing fraction
    /// finishes immediately (reduced motion or an interrupted frame).
    /// Returns true only when the texture was written.
    pub fn advance(&mut self, live: &mut [u32], fraction: Option<u16>) -> bool {
        let Some(goal) = &self.goal else { return false };
        if goal.is_empty() || goal.len() != live.len() {
            self.discard();
            return false;
        }
        let next = fraction.unwrap_or(256).min(256);
        if next >= 256 {
            live.copy_from_slice(goal);
            self.discard();
            return true;
        }
        if next <= self.amount {
            return false;
        }
        let remaining = 256 - u32::from(self.amount);
        let k = (256 * u32::from(next - self.amount) + remaining / 2) / remaining;
        self.amount = next;
        blend(live, goal, k);
        true
    }
}

/// Interpolate two 8-bit channels per multiply. Each lane fits in 16 bits
/// even at 255 including the rounding bias. The loop can auto-vectorize.
fn blend(pixels: &mut [u32], next: &[u32], k: u32) {
    const MASK: u32 = 0x00ff00ff;
    let inv = 256 - k;
    for (x, &y) in pixels.iter_mut().zip(next) {
        let rb = ((*x & MASK) * inv + (y & MASK) * k + 0x00800080) >> 8;
        let ga = ((*x >> 8 & MASK) * inv + (y >> 8 & MASK) * k + 0x00800080) & !MASK;
        *x = (rb & MASK) | ga;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn shared_surfaces_stay_immutable_and_completion_reuses_the_actual_decode() {
        let old = Arc::new(vec![0xff00_0000; 5]);
        let next = Arc::new(vec![0xffff_ffff; 5]);
        let mut live = old.clone();
        let mut film = Dissolve::default();
        film.begin_shared(next.clone());
        assert!(!film.advance_shared(&mut live, Some(0)));
        assert!(Arc::ptr_eq(&old, &live));
        assert!(film.advance_shared(&mut live, Some(128)));
        assert_eq!(old[0], 0xff00_0000);
        assert_eq!(live[0], 0xff80_8080);
        assert!(!film.advance_shared(&mut live, Some(128)));
        assert!(film.advance_shared(&mut live, None));
        assert!(Arc::ptr_eq(&next, &live));
        assert!(!film.active());
    }

    #[test]
    fn each_lane_matches_a_scalar_blend_at_every_weight() {
        let from = [0x018040ff, 0xff00_7025, 0xffff_ffff, 0];
        let to = [0x7f00_c098, 0xf0ff_3044, 0xffff_ffff, 0xff00_ffff];
        for k in 0..=256 {
            let mut pixels = from;
            blend(&mut pixels, &to, k);
            for ((a, b), result) in from.iter().zip(to).zip(pixels) {
                for shift in [0, 8, 16, 24] {
                    let lane = |n: u32| n >> shift & 255;
                    assert_eq!(
                        lane(result),
                        (lane(*a) * (256 - k) + lane(b) * k + 128) >> 8
                    );
                }
            }
        }
    }

    #[test]
    fn continuous_reverse_resize_and_reduced_motion() {
        let mut film = Dissolve::default();
        let mut live = [0xff00_0000; 5];
        let pointer = live.as_ptr();
        film.begin(vec![0xffff_ffff; 5]);
        assert!(film.advance(&mut live, Some(128)));
        assert_eq!(live, [0xff80_8080; 5]);
        assert!(!film.advance(&mut live, Some(128)));
        film.begin(vec![0xff00_0000; 5]);
        assert!(!film.advance(&mut live, Some(0)));
        assert_eq!(live, [0xff80_8080; 5]);
        assert!(film.advance(&mut live, Some(128)));
        assert_eq!(live, [0xff40_4040; 5]);
        assert!(film.advance(&mut live, None));
        assert_eq!(live, [0xff00_0000; 5]);
        assert!(!film.advance(&mut live, Some(256)));
        film.begin(vec![0; 4]);
        assert!(!film.advance(&mut live, None));
        assert_eq!(live.as_ptr(), pointer);
    }
}
