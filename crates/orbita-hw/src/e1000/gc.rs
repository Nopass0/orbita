//! Copper 82544GC rev. 03, conventional 32-bit PCI only.
//! See docs/drivers/e1000.md for scope, reset and descriptor restrictions.

use super::{E1000, E1000Error, REG_STATUS};

const CTRL_EXT: usize = 0x18;
const EE_RST: u32 = 1 << 13;
const TBI_MODE: u32 = 1 << 5;
const BUS64: u32 = 1 << 12;
const PCIX_MODE: u32 = 1 << 13;
const BAR_BYTES: u64 = 0x2_0000;

fn preflight(
    revision: u8,
    interface: u8,
    command: u32,
    base: u64,
    status: impl FnOnce() -> u32,
) -> Result<(), &'static str> {
    if revision != 3 || interface != 0 {
        return Err("82544gc: unsupported PCI revision or interface");
    }
    // Do not switch on a disabled BAR just to identify a bus mode.
    if command & 2 == 0 || command == 0xffff {
        return Err("82544gc: firmware MMIO unavailable");
    }
    if !(0x10_0000..=0x1_0000_0000 - BAR_BYTES).contains(&base) || base % BAR_BYTES != 0 {
        return Err("82544gc: invalid BAR0 aperture");
    }
    let value = status();
    // Do not submit unmodified legacy descriptors in PCI-X mode. In that
    // mode this MAC has restrictions on the final bytes of a TX fragment.
    if value == 0 || value & (PCIX_MODE | BUS64 | TBI_MODE) != 0 {
        return Err("82544gc: unsupported STATUS or bus mode");
    }
    Ok(())
}

impl E1000 {
    /// # Safety
    /// Requires a checked, identity-mapped BAR0 on 8086:100c.
    pub(crate) unsafe fn check_gc(
        base: u64,
        revision: u8,
        interface: u8,
        command: u32,
    ) -> Result<(), &'static str> {
        preflight(revision, interface, command, base, || unsafe {
            core::ptr::read_volatile((base + REG_STATUS as u64) as *const u32)
        })
    }

    /// The 82544 does not automatically reload the receive address on
    /// reset. Ask for an EEPROM reload, then inspect RAR0. No EEPROM writes.
    pub(super) fn reload_gc(&self) -> Result<(), E1000Error> {
        delay(10)?;
        let ctrl = self.read32(CTRL_EXT);
        if ctrl == u32::MAX {
            return Err(E1000Error::MacUnavailable);
        }
        self.write32(CTRL_EXT, ctrl | EE_RST);
        self.read32(REG_STATUS);
        delay(2_000)
    }
}

fn delay(us: u32) -> Result<(), E1000Error> {
    // The BSP's calibrated timer is installed later. A conservative
    // 10 GHz upper bound permits a longer delay on slower CPUs. Never
    // spin forever if the platform has a stopped or discontinuous TSC.
    #[cfg(target_arch = "x86_64")]
    if waited(us, 4_000_000, || unsafe { core::arch::x86_64::_rdtsc() }) {
        return Ok(());
    }
    Err(E1000Error::ResetTimeout)
}

fn waited(us: u32, spins: usize, mut ticks: impl FnMut() -> u64) -> bool {
    let start = ticks();
    for _ in 0..spins {
        let Some(elapsed) = ticks().checked_sub(start) else {
            return false;
        };
        if elapsed >= u64::from(us) * 10_000 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_read_a_mapped_known_function() {
        let never = || panic!("must reject before reading registers");
        for (rev, interface, command, base) in [
            (2, 0, 2, 0xf000_0000),
            (3, 1, 2, 0xf000_0000),
            (3, 0, 4, 0xf000_0000),
            (3, 0, 0xffff, 0xf000_0000),
            (3, 0, 2, 0),
            (3, 0, 2, 0xf000_0004),
            (3, 0, 2, 0x1_0000_0000),
        ] {
            assert!(preflight(rev, interface, command, base, never).is_err());
        }
    }

    #[test]
    fn reject_pcix_and_fiber_even_when_link_is_up() {
        let probe = |status| preflight(3, 0, 6, 0xf000_0000, || status);
        for status in [0, u32::MAX, TBI_MODE | 3, BUS64 | 3, PCIX_MODE | 3] {
            assert!(probe(status).is_err());
        }
        assert!(probe(0x8008_0783).is_ok());
        assert!(probe(0x80).is_ok()); // cable disconnected
    }

    #[test]
    fn reload_has_a_minimum_wait_and_a_hard_limit() {
        assert!(!waited(10, 3, || 4));
        assert!(!waited(10, 2, {
            let mut n = 42;
            move || {
                n -= 1;
                n
            }
        }));
        let mut n = 0;
        assert!(waited(10, 4, || {
            n += 50_000;
            n
        }));
        assert_eq!(n, 150_000);
    }
}
