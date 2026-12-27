//! Frequency of the x86 timestamp counter. The timer may be polled late
//! under load. Compare actual counter deltas instead of assuming a fixed
//! number of TSC cycles at the end of a nominal delay.
use crate::io::Port;
use core::arch::x86_64::{__cpuid, _mm_lfence, _rdtsc};

const PIT_HZ: u64 = 1_193_182;
const MIN_TICKS: u16 = 18_000; // about 15 ms
const ATTEMPTS: usize = 6;
const POLLS: usize = 65_536;

/// How the BSP determined the TSC rate during boot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// CPUID leaf 0x15 supplied both the TSC ratio and the crystal frequency.
    Crystal,
    /// The rate was measured against latched samples of PIT channel two.
    Pit,
    /// No usable hardware rate was available. Time is approximate.
    Estimate,
}

/// A positive TSC frequency in cycles per second and its source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frequency {
    /// TSC cycles per second.
    pub hz: u64,
    /// Hardware source or explicit fallback.
    pub source: Source,
}

fn plausible(hz: u64) -> Option<u64> {
    (100_000_000..=20_000_000_000).contains(&hz).then_some(hz)
}

fn crystal(denominator: u32, numerator: u32, reference: u32) -> Option<u64> {
    let product = u64::from(reference) * u64::from(numerator);
    plausible(product.checked_div(u64::from(denominator))?)
}

#[derive(Clone, Copy, Debug)]
struct Latch {
    before: u64,
    after: u64,
    count: u16,
}

impl Latch {
    fn midpoint(self) -> Option<u64> {
        Some(self.before + self.after.checked_sub(self.before)? / 2)
    }
}

fn measure(start: Latch, end: Latch) -> Option<u64> {
    let ticks = start.count.checked_sub(end.count)?;
    if ticks < MIN_TICKS || end.count == 0 || start.after > end.before {
        return None;
    }
    let elapsed = end.midpoint()?.checked_sub(start.midpoint()?)?;
    // A long wait between latches is fine. A long pause around the I/O
    // instruction makes the exact instant of the latch uncertain.
    let uncertainty = (start.after - start.before).checked_add(end.after - end.before)?;
    if uncertainty > elapsed / 500 {
        return None;
    }
    plausible(elapsed.checked_mul(PIT_HZ)? / u64::from(ticks))
}

fn choose(crystal: Option<u64>, mut sample: impl FnMut() -> Option<u64>) -> Frequency {
    if let Some(hz) = crystal {
        return Frequency {
            hz,
            source: Source::Crystal,
        };
    }
    let mut rates = [0; 3];
    let mut used = 0;
    for _ in 0..ATTEMPTS {
        if let Some(hz) = sample() {
            rates[used] = hz;
            used += 1;
            if used == rates.len() {
                break;
            }
        }
    }
    if used == 0 {
        return Frequency {
            hz: 2_000_000_000,
            source: Source::Estimate,
        };
    }
    rates[..used].sort_unstable();
    Frequency {
        hz: rates[(used - 1) / 2],
        source: Source::Pit,
    }
}

// Order both timestamp reads around the latch command. They are rare
// at boot and never used by the normal scheduler or the clock fast path.
fn stamp() -> u64 {
    // SAFETY: all x86-64 targets support LFENCE. Only called in ring zero.
    unsafe {
        _mm_lfence();
        let ticks = _rdtsc();
        _mm_lfence();
        ticks
    }
}

unsafe fn pit() -> Option<u64> {
    let mut gate = Port::<u8>::new(0x61);
    let mut command = Port::<u8>::new(0x43);
    let mut data = Port::<u8>::new(0x42);
    // SAFETY: exclusive PIT channel two ownership required by calibrate().
    // Keep the speaker off and raise GATE only after loading both bytes.
    let saved = unsafe {
        let saved = gate.read();
        gate.write(saved & !3);
        command.write(0xb0);
        data.write(0xff);
        data.write(0xff);
        gate.write((saved & !3) | 1);
        saved
    };
    let mut latch = || {
        // SAFETY: the command latches only the selected channel. Read
        // both bytes before the next latch and reject terminal counts.
        unsafe {
            let before = stamp();
            command.write(0x80);
            let after = stamp();
            let count = u16::from_le_bytes([data.read(), data.read()]);
            if gate.read() & 0x20 != 0 || count == 0 {
                return None;
            }
            Some(Latch {
                before,
                after,
                count,
            })
        }
    };
    let sample = (|| {
        let start = latch()?;
        for _ in 0..POLLS {
            let end = latch()?;
            if start.count.checked_sub(end.count)? >= MIN_TICKS {
                return measure(start, end);
            }
            core::hint::spin_loop();
        }
        None
    })();
    // SAFETY: restore the original gate and speaker controls even on timeout.
    unsafe { gate.write(saved) };
    sample
}

/// Prefer a complete CPUID 0x15 ratio and crystal. Otherwise take the
/// median of up to three valid PIT samples within a bounded retry budget.
///
/// # Safety
/// Call only at CPL0 on the boot processor before concurrent device use.
/// The caller must own PIT channel two, its gate and the speaker. This
/// leaves channel two in mode zero and restores the gate controls.
pub unsafe fn calibrate() -> Frequency {
    let hz = if __cpuid(0).eax >= 0x15 {
        let leaf = __cpuid(0x15);
        crystal(leaf.eax, leaf.ebx, leaf.ecx)
    } else {
        None
    };
    // SAFETY: the caller guarantees exclusive access during early boot.
    choose(hz, || unsafe { pit() })
}

#[cfg(test)]
mod tests;
