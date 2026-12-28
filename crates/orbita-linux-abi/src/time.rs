//! Distinguish monotonic deadlines from civil time. Absolute times retain
//! sub-millisecond offsets even on machines whose tick is one millisecond.
use crate::kernel::services;
pub(crate) use core::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Instant(Duration);

impl Instant {
    pub fn now() -> Self {
        Self(Duration::from_nanos(services().map_or(0, |s| (s.now_ns)())))
    }
    #[cfg(target_os = "uefi")]
    pub(crate) fn process_origin(self) -> (Self, u64) {
        // CONTEXT_RUN carries a whole-millisecond origin. Choose it once
        // for *both* paths, then preserve every fraction of elapsed time.
        let ms = self.0.as_millis() as u64;
        (Self(Duration::from_millis(ms)), ms)
    }

    pub fn elapsed(self) -> Duration {
        Self::now().saturating_duration_since(self)
    }
    pub fn saturating_duration_since(self, prior: Self) -> Duration {
        self.0.saturating_sub(prior.0)
    }
    pub fn checked_add(self, duration: Duration) -> Option<Self> {
        self.0.checked_add(duration).map(Self)
    }
}

impl core::ops::Add<Duration> for Instant {
    type Output = Self;
    fn add(self, duration: Duration) -> Self {
        Self(self.0.saturating_add(duration))
    }
}

pub(crate) struct SystemTime(Option<Duration>);
pub(crate) const UNIX_EPOCH: SystemTime = SystemTime(Some(Duration::ZERO));

impl SystemTime {
    pub fn now() -> Self {
        Self(
            services()
                .and_then(|s| (s.wall_ns)())
                .map(Duration::from_nanos),
        )
    }
    pub fn duration_since(self, epoch: Self) -> Result<Duration, ()> {
        self.0.ok_or(())?.checked_sub(epoch.0.ok_or(())?).ok_or(())
    }
}
