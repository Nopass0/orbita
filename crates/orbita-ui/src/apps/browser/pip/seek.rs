//! A pointer drag previews a fraction of the currently playable span. Only
//! releasing over the transport commits a seek to the original decoder.
use crate::{Rect, apps::video::Embedded, ui::Ui};

#[derive(Clone, Copy, Default)]
pub(super) struct Scrub {
    held: Option<f32>,
}

#[derive(Clone, Copy)]
pub(super) struct Span {
    first: f64,
    last: f64,
}

impl Span {
    /// The left edge can move when MediaSource removes buffered frames.
    /// Avoid a jump to an unavailable frame just beyond an unfinished clip.
    pub(super) fn new(first: f64, buffered: f64, live: bool, loading: bool) -> Option<Self> {
        let margin = if live {
            0.35
        } else if loading {
            0.001
        } else {
            0.
        };
        let last = buffered - margin;
        (first.is_finite() && first >= 0. && last.is_finite() && last > first)
            .then_some(Self { first, last })
    }

    fn fraction(self, time: f64) -> f32 {
        ((time - self.first) / (self.last - self.first)).clamp(0., 1.) as f32
    }

    fn time(self, fraction: f32) -> f64 {
        self.first + (self.last - self.first) * f64::from(fraction.clamp(0., 1.))
    }
}

impl Scrub {
    pub(super) fn held(self) -> bool {
        self.held.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.held = None;
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        owner: u64,
        row: Rect,
        span: Span,
        movie: &mut Embedded,
    ) {
        let track = row.center_box(row.w - 20., 6.);
        let mut progress = self.held.unwrap_or_else(|| span.fraction(movie.position()));
        ui.slider(owner, track, &mut progress);
        if ui.active != Some(owner) {
            self.cancel();
            return;
        }
        let Some(pointer) = ui
            .input
            .mouse
            .filter(|p| p.x.is_finite() && p.y.is_finite())
        else {
            self.cancel();
            return;
        };
        if ui.left_released() {
            // A release can arrive at a different x from the last motion.
            // Moving off the row vertically cancels the operation.
            if self.held.take().is_some() && (row.y..=row.bottom()).contains(&pointer.y) {
                let fraction = (pointer.x - track.x) / track.w;
                movie.seek(span.time(fraction));
                ui.anims.mark_active();
            }
        } else if ui.left_pressed() || self.held() {
            self.held = Some(progress);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimmed_windows_and_unfinished_streams_have_no_unreachable_tail() {
        let vod = Span::new(0., 12., false, false).unwrap();
        assert_eq!(vod.time(1.), 12.);
        let compact = Span::new(15., 25., false, true).unwrap();
        assert_eq!(compact.time(-0.5), 15.);
        assert!((compact.time(1.5) - 24.999).abs() < 1e-6);
        assert_eq!(compact.fraction(8.), 0.);
        assert_eq!(compact.fraction(26.), 1.);
        let live = Span::new(0., 3., true, true).unwrap();
        assert!((live.time(1.) - 2.65).abs() < 1e-6);
        assert!((live.fraction(live.time(0.7)) - 0.7).abs() < 1e-6);
        assert!(Span::new(0., 0.2, true, true).is_none());
        for (a, b) in [
            (f64::NAN, 2.),
            (1., f64::INFINITY),
            (1., 1.),
            (2., 1.),
            (-1., 1.),
        ] {
            assert!(Span::new(a, b, false, false).is_none());
        }
    }
}
