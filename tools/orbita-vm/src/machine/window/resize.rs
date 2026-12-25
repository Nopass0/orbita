//! One pending resolution request and one completed Vulkan texture. The
//! last submitted frame stays visible while the guest reflows its desktop.
use super::PhysicalSize;
use orbita_proto::vm::{DesktopMode, MAX_DISPLAY_PIXELS};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Resize drags can deliver hundreds of events. Only reallocate the guest
/// raster after the client area has been stable for part of a second.
const QUIET: Duration = Duration::from_millis(85);

fn fit(size: PhysicalSize<u32>) -> Option<DesktopMode> {
    let (w, h) = (size.width, size.height);
    if w == 0 || h == 0 {
        return None;
    }
    if let Some(mode) = DesktopMode::new(w, h) {
        return Some(mode);
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let min = (800.0 / w).max(540.0 / h);
    let max = (2048.0 / w)
        .min(2048.0 / h)
        .min((MAX_DISPLAY_PIXELS as f64 / (w * h)).sqrt());
    // If the host is too narrow or too wide, keep the closest valid
    // desktop aspect ratio and letterbox. Never stretch either axis.
    let scale = 1f64.max(min).min(max);
    let x = ((w * scale).floor() as u32).clamp(800, 2048);
    let y = ((h * scale).floor() as u32).clamp(540, 2048);
    DesktopMode::new(x, y)
}

#[derive(Default)]
struct Pending {
    mode: Option<(Instant, DesktopMode)>,
}
impl Pending {
    fn propose(&mut self, size: PhysicalSize<u32>, now: Instant) {
        let mode = fit(size);
        if self.mode.map(|(_, mode)| mode) != mode {
            self.mode = mode.map(|m| (now, m));
        }
    }
    fn take(&mut self, now: Instant) -> Option<DesktopMode> {
        let (since, mode) = self.mode?;
        if now.saturating_duration_since(since) < QUIET {
            return None;
        }
        self.mode = None;
        Some(mode)
    }
}

#[derive(Default)]
pub(super) struct Exchange {
    waiting: AtomicBool,
    pending: Mutex<Pending>,
    ready: Mutex<Option<wgpu::Texture>>,
}

impl Exchange {
    pub(super) fn propose(&self, size: PhysicalSize<u32>) {
        let mut pending = self.pending.lock().unwrap();
        pending.propose(size, Instant::now());
        self.waiting
            .store(pending.mode.is_some(), Ordering::Release);
    }
    pub(super) fn take(&self) -> Option<DesktopMode> {
        if !self.waiting.load(Ordering::Acquire) {
            return None;
        }
        let mut pending = self.pending.try_lock().ok()?;
        let mode = pending.take(Instant::now())?;
        self.waiting.store(false, Ordering::Release);
        Some(mode)
    }
    pub(super) fn replace(&self, texture: wgpu::Texture) {
        let previous = self.ready.lock().unwrap().replace(texture);
        drop(previous);
    }
    pub(super) fn current(&self) -> Option<wgpu::Texture> {
        self.ready.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_content_size_is_exact_and_extremes_remain_addressable() {
        let mode = |w, h| fit(PhysicalSize::new(w, h)).unwrap().size();
        assert_eq!(mode(1280, 800), (1280, 800));
        assert_eq!(mode(1920, 1044), (1920, 1044));
        assert_eq!(mode(1920, 1080), (1920, 1080));
        for w in [1, 400, 854, 1366, 1920, 2048, 3840, 8192, u32::MAX] {
            for h in [1, 299, 720, 1080, 2048, 2160, u32::MAX] {
                let (x, y) = mode(w, h);
                assert!(
                    x * y <= MAX_DISPLAY_PIXELS && x >= 800 && y >= 540 && x <= 2048 && y <= 2048
                );
            }
        }
        assert!(fit(PhysicalSize::new(0, 900)).is_none());
    }
    #[test]
    fn coalesces_resize_bursts_and_does_not_restart_for_identical_geometry() {
        let start = Instant::now();
        let mut request = Pending::default();
        for n in 0..40 {
            request.propose(
                PhysicalSize::new(900 + n, 600),
                start + Duration::from_millis(n.into()),
            );
        }
        assert_eq!(request.take(start + QUIET), None);
        request.propose(PhysicalSize::new(939, 600), start + QUIET);
        let settled = start + QUIET + Duration::from_millis(39);
        assert_eq!(request.take(settled).unwrap().size(), (939, 600));
        assert_eq!(request.take(settled), None);
        request.propose(PhysicalSize::new(1920, 1080), settled);
        request.propose(PhysicalSize::new(0, 0), settled);
        assert_eq!(request.take(settled + QUIET), None);
    }
}
