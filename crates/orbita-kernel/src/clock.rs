//! Experiment: use a firmware-calibrated BSP TSC for TIME_MS.
//!
//! The TSC is not assumed invariant on unproven hardware. The opt-in pilot
//! only tests current QEMU/BSP behavior; it does not change interrupt policy.
use core::sync::atomic::{AtomicU64, Ordering};

const SAMPLE_US: u64 = 25_000;
const MIN_HZ: u64 = 1_000_000;
const MAX_HZ: u64 = 20_000_000_000;

#[cfg(not(test))]
static ORIGIN: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static HZ: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static LAST_MS: AtomicU64 = AtomicU64::new(0);

/// Convert three independent elapsed cycle samples to a bounded median rate.
/// Reject stopped or inconsistent counters instead of guessing a frequency.
fn checked_rate(deltas: [u64; 3]) -> Option<u64> {
    let mut hz = [0; 3];
    for (rate, cycles) in hz.iter_mut().zip(deltas) {
        *rate = u64::try_from((cycles as u128 * 1_000_000) / SAMPLE_US as u128).ok()?;
        if !(MIN_HZ..=MAX_HZ).contains(rate) {
            return None;
        }
    }
    hz.sort_unstable();
    // Each firmware stall may overrun; at most 5% range versus the median.
    (hz[2] - hz[0] <= hz[1] / 20).then_some(hz[1])
}

/// Elapsed whole milliseconds, saturating on a counter before the origin.
fn elapsed_ms(origin: u64, current: u64, hz: u64) -> u64 {
    (current.saturating_sub(origin) as u128 * 1_000 / hz as u128) as u64
}

/// Hold the last reported time across a counter regression or racing reads.
fn advance(last: &AtomicU64, value: u64) -> u64 {
    last.fetch_max(value, Ordering::Relaxed).max(value)
}

#[cfg(not(test))]
fn read_ticks() -> u64 {
    // SAFETY: x86-64 baseline has LFENCE and the caller checked CPUID.TSC.
    // Fences keep unrelated work outside the calibration samples.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        let ticks = core::arch::x86_64::_rdtsc();
        core::arch::x86_64::_mm_lfence();
        ticks
    }
}

/// Calibrate on the BSP, exactly once while UEFI boot services are active.
/// Return `None` when CPUID or the measured rate rejects the pilot.
#[cfg(not(test))]
pub(crate) fn initialize() -> Option<u64> {
    // CPUID leaf 1 EDX[4] advertises RDTSC.
    if core::arch::x86_64::__cpuid(1).edx & (1 << 4) == 0 {
        return None;
    }
    let origin = read_ticks();
    let mut deltas = [0; 3];
    for cycles in &mut deltas {
        let start = read_ticks();
        uefi::boot::stall(core::time::Duration::from_micros(SAMPLE_US));
        *cycles = read_ticks().checked_sub(start)?;
    }
    let rate = checked_rate(deltas)?;
    ORIGIN.store(origin, Ordering::Relaxed);
    HZ.store(rate, Ordering::Release);
    Some(rate)
}

/// Read the optional BSP clock in whole milliseconds after calibration.
/// No UEFI call is made after boot and no interrupts are enabled here.
#[cfg(not(test))]
pub(crate) fn now_ms() -> Option<u64> {
    let rate = HZ.load(Ordering::Acquire);
    (rate != 0).then(|| {
        let value = elapsed_ms(ORIGIN.load(Ordering::Relaxed), read_ticks(), rate);
        advance(&LAST_MS, value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: u64 = 62_500_000; // 2.5 GHz for a 25 ms stall.

    #[test]
    fn uses_median_independent_of_sample_order() {
        assert_eq!(
            checked_rate([BASE + 1_000, BASE - 1_000, BASE]),
            Some(2_500_000_000)
        );
    }

    #[test]
    fn rejects_stopped_implausible_or_inconsistent_calibration() {
        for bad in [0, 24_999, BASE * 2, u64::MAX] {
            assert_eq!(checked_rate([BASE, bad, BASE]), None);
        }
    }

    #[test]
    fn keeps_elapsed_math_bounded_and_discards_sub_ms_fractions() {
        assert_eq!(elapsed_ms(10, 2_500_009, 2_500_000_000), 0);
        assert_eq!(elapsed_ms(10, 2_500_010, 2_500_000_000), 1);
        assert_eq!(elapsed_ms(10, 9, 2_500_000_000), 0);
        assert_eq!(elapsed_ms(0, u64::MAX, MIN_HZ), u64::MAX / 1000);
    }

    #[test]
    fn clamps_backwards_samples_without_faking_progress() {
        let last = AtomicU64::new(0);
        assert_eq!(advance(&last, 15), 15);
        assert_eq!(advance(&last, 11), 15);
        assert_eq!(advance(&last, 15), 15);
        assert_eq!(advance(&last, 16), 16);
    }
}
