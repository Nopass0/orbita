//! Prepare at most one frame ahead when there is slack before the next
//! deadline. VIEW_FRAME has already copied the visible RGB image, so this
//! reuses the decoder's own buffer. A hold or pause never submits the
//! speculative frame early.
use crate::stream::{Error, Movie};
use std::time::Instant;

#[derive(Default)]
pub struct Presentation {
    pub visible: Option<usize>,
    failed: Option<(usize, Error)>,
    cost_ms: u64,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Frame {
    Held,
    Seeking,
    Shown { prepared: bool },
}

/// Counts successful handoffs to the window, not physical display refreshes.
/// A new selection, seek, pause or speed change begins a fresh interval.
#[derive(Default)]
pub struct Stats {
    start: Option<u64>,
    previous_ms: u64,
    last: usize,
    sent: usize,
    skipped: usize,
    ready: usize,
    longest_ms: u64,
}

impl Stats {
    pub fn record(&mut self, frame: Frame, index: usize, now: u64) -> Option<String> {
        let Frame::Shown { prepared } = frame else { return None };
        let elapsed = now.saturating_sub(*self.start.get_or_insert(now));
        if self.sent > 0 {
            self.skipped += index.saturating_sub(self.last + 1);
            self.longest_ms = self.longest_ms.max(now.saturating_sub(self.previous_ms));
        }
        self.sent += 1;
        self.previous_ms = now;
        self.last = index;
        self.ready += usize::from(prepared);
        if elapsed < 2000 { return None; }
        // The first picture starts the interval and contributes no frame gap.
        let fps = (self.sent - 1) as f64 * 1000. / elapsed as f64;
        let text = format!("{fps:.1} fps · {} ms · {} / {} · −{}",
                           self.longest_ms, self.ready, self.sent, self.skipped);
        *self = Self::default();
        Some(text)
    }
}

/// Console-only decoder measurement. Count both audio and video, without
/// queueing PCM, creating a window or sleeping until presentation time.
pub fn benchmark(movie: &mut Movie, start: usize) -> Result<(), Error> {
    let last = movie.frame_at(movie.duration());
    let mut samples = 0;
    let mut count = 0;
    let mut max_us = 0;
    let mark = Instant::now();
    for i in start..=last.min(start.saturating_add(239)) {
        let t = Instant::now();
        movie.decode(i)?;
        movie.audio(movie.frame_start(i), 1000, Default::default(), |pcm, _| {
            samples += pcm.len();
            true
        });
        max_us = max_us.max(t.elapsed().as_micros());
        count += 1;
    }
    let us = mark.elapsed().as_micros().max(1);
    let fps = f64::from(count) * 1_000_000. / us as f64;
    println!("video: decode frames={count} samples={samples} us={us} max_us={max_us} fps={fps:.1}");
    Ok(())
}

impl Presentation {
    fn decode(&mut self, source: &mut Movie, index: usize, budget: usize) -> Result<bool, Error> {
        let start = Instant::now();
        let result = source.decode_step(index, budget);
        let elapsed = start.elapsed().as_millis() as u64;
        // A seek can take up to three packets. Estimate ordinary frame cost
        // from adjacent frames so a seek or a slow first allocation does
        // not prevent prefetching several future frames.
        if self.visible.is_some_and(|i| i + 1 == index) {
            let sample = elapsed.clamp(1, 250);
            self.cost_ms = if self.cost_ms == 0 { sample } else {
                (self.cost_ms * 2 + sample + 1) / 3
            };
        }
        result
    }

    fn can_prepare(&self, slack: u64) -> bool {
        // Starting a short decode just before its deadline is less costly
        // than waking, then doing that same work after the deadline. Limit
        // how far this can run over to 6 ms. Long frames must fit in full.
        let estimate = self.cost_ms;
        let needed = if estimate > 20 { estimate + 1 }
            else { estimate.saturating_sub(6).max(3) };
        slack >= needed
    }

    pub fn show(&mut self, movie: &mut Movie, index: usize,
                present: impl FnOnce(&[u8], u32, u32) -> bool) -> Result<Frame, Error> {
        if self.visible == Some(index) { return Ok(Frame::Held); }
        if let Some((bad, err)) = self.failed.take() && bad == index {
            return Err(err);
        }
        let prepared = movie.current == Some(index);
        if !prepared && !self.decode(movie, index, 3)? { return Ok(Frame::Seeking); }
        if !present(&movie.pixels, movie.width, movie.height) { return Err(Error::Display); }
        self.visible = Some(index);
        Ok(Frame::Shown { prepared })
    }

    pub fn prepare(&mut self, movie: &mut Movie, budget_ms: u64) {
        let Some(index) = self.visible else { return; };
        if self.failed.is_some() || movie.current != Some(index) ||
           !self.can_prepare(budget_ms) || movie.deadline(index) >= movie.duration() {
            return;
        }
        // One packet only, even if a later presentation timestamp requires
        // decoding multiple reference frames. Complete it on the next tick.
        if let Err(error) = self.decode(movie, index + 1, 1) {
            self.failed = Some((index + 1, error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use crate::player::DEMO;

    fn show(p: &mut Presentation, movie: &mut Movie, index: usize) -> Frame {
        for _ in 0..16 {
            let frame = p.show(movie, index, |bytes, w, h| bytes.len() == (w*h*3) as usize).unwrap();
            if frame != Frame::Seeking { return frame; }
        }
        panic!("decoder made no progress");
    }

    #[test]
    fn preload_requires_real_slack_and_avoids_starting_a_long_decode_too_late() {
        let mut p = Presentation::default();
        assert!(!p.can_prepare(0));
        assert!(!p.can_prepare(2));
        assert!(p.can_prepare(3));
        p.cost_ms = 12;
        assert!(!p.can_prepare(5));
        assert!(p.can_prepare(6));
        p.cost_ms = 28;
        assert!(!p.can_prepare(28));
        assert!(p.can_prepare(29));
    }

    #[test]
    fn stats_measure_accepted_frames_and_ignore_paused_repaints() {
        let mut stats = Stats::default();
        let fresh = Frame::Shown { prepared: false };
        let ready = Frame::Shown { prepared: true };
        assert_eq!(stats.record(fresh, 3, 20), None);
        assert_eq!(stats.record(Frame::Held, 3, 200), None);
        assert_eq!(stats.record(ready, 5, 1020), None);
        assert_eq!(stats.record(Frame::Seeking, 6, 1030), None);
        assert_eq!(stats.record(ready, 6, 2020).as_deref(), Some("1.0 fps · 1000 ms · 2 / 3 · −1"));
        assert_eq!(stats.record(ready, 101, 7000), None);
    }

    #[test]
    fn preparation_reuses_rgb_and_never_displays_the_next_frame_on_pause() {
        let mut movie = Movie::open(Cursor::new(DEMO)).unwrap();
        let mut display = Presentation::default();
        assert_eq!(show(&mut display, &mut movie, 0), Frame::Shown { prepared: false });
        let first = movie.pixels.clone();
        let ptr = movie.pixels.as_ptr();
        display.prepare(&mut movie, 1);
        assert_eq!(movie.current, Some(0));
        display.prepare(&mut movie, 500);
        assert_eq!(movie.pixels.as_ptr(), ptr);
        assert_eq!(movie.current, Some(1));
        assert_ne!(first, movie.pixels);
        assert_eq!(display.show(&mut movie, 0, |_,_,_| panic!("early presentation")), Ok(Frame::Held));
        assert_eq!(display.visible, Some(0));
        assert_eq!(show(&mut display, &mut movie, 1), Frame::Shown { prepared: true });
        display.prepare(&mut movie, 500);
        show(&mut display, &mut movie, 0);
        assert_eq!(movie.pixels, first);
    }

    #[test]
    fn reordered_frames_and_late_jumps_match_direct_decode() {
        let input = include_bytes!("../assets/reordered.mp4");
        let mut movie = Movie::open(Cursor::new(input.as_slice())).unwrap();
        let mut reference = Movie::open(Cursor::new(input.as_slice())).unwrap();
        let mut p = Presentation::default();
        for i in [0, 1, 2, 3, 4, 9, 10, 5, 3, 0, 12, 13, 14] {
            let mut actual = Vec::new();
            for _ in 0..16 {
                let event = p.show(&mut movie, i, |rgb, _, _| {
                    actual.extend_from_slice(rgb);
                    true
                }).unwrap();
                if event != Frame::Seeking { break; }
            }
            reference.decode(i).unwrap();
            assert_eq!(actual, reference.pixels, "presentation {i}");
            p.prepare(&mut movie, 500);
        }
        assert_eq!(movie.current, Some(14));
    }

    #[test]
    fn a_rejected_picture_never_becomes_visible() {
        let mut movie = Movie::open(Cursor::new(DEMO)).unwrap();
        let mut p = Presentation::default();
        assert_eq!(p.show(&mut movie, 0, |_, _, _| false), Err(Error::Display));
        assert_eq!(p.visible, None);
    }
}
