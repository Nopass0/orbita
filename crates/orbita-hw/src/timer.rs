use crate::{IRQ_BASE_VECTOR, LocalApicInfo, SPURIOUS_VECTOR};

const LVT_TIMER_OFFSET: u32 = 0x320;
const INITIAL_COUNT_OFFSET: u32 = 0x380;
const DIVIDE_CONFIG_OFFSET: u32 = 0x3E0;
const LVT_MASKED: u32 = 1 << 16;
const X2APIC_MSR_BASE: u32 = 0x800;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum LocalApicRegister {
    Mmio(u64),
    Msr(u32),
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum ClockSource {
    Tsc,
    Apic,
    HpET,
    Pit,
    Unknown,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct TimerTick(pub u64);

#[derive(Debug, Copy, Clone)]
pub struct TimerTopology {
    pub source: ClockSource,
    pub tick_hz: u64,
}

#[derive(Debug, Copy, Clone)]
pub struct TimerPlan {
    pub quantum_hz: u32,
    pub source: &'static str,
    pub preemptive_ready: bool,
}

#[derive(Debug, Copy, Clone)]
pub struct LapicTimerState {
    pub configured: bool,
    pub vector: u8,
    pub initial_count: u32,
    pub divide: u32,
    pub masked: bool,
}

pub fn bootstrap_plan() -> TimerPlan {
    TimerPlan {
        quantum_hz: 1000,
        source: "pit->apic-transition",
        preemptive_ready: false,
    }
}

/// Configures the current CPU's LAPIC timer in masked one-shot mode.
///
/// Call from the kernel with APIC information probed on the current CPU.
/// The timer remains masked until interrupt delivery is ready.
pub fn prepare_lapic_timer(apic: &LocalApicInfo, vector: u8) -> LapicTimerState {
    configure_lapic_timer(apic, vector, |register, value| unsafe {
        match register {
            LocalApicRegister::Mmio(address) => (address as *mut u32).write_volatile(value),
            LocalApicRegister::Msr(index) => {
                orbita_arch_x86_64::msr::write(index, u64::from(value));
            }
        }
    })
}

fn configure_lapic_timer(
    apic: &LocalApicInfo,
    vector: u8,
    mut write: impl FnMut(LocalApicRegister, u32),
) -> LapicTimerState {
    let mut state = LapicTimerState {
        configured: false,
        vector,
        initial_count: 100_000,
        divide: 0b1011,
        masked: true,
    };
    if !apic.present || !apic.enabled || !(IRQ_BASE_VECTOR..SPURIOUS_VECTOR).contains(&vector) {
        return state;
    }

    let mmio = apic.mmio_base();
    if !apic.x2apic_active && mmio.is_none() {
        return state;
    }
    let register = |offset| match mmio {
        Some(base) => LocalApicRegister::Mmio(base + u64::from(offset)),
        None => LocalApicRegister::Msr(X2APIC_MSR_BASE + (offset >> 4)),
    };
    // Mask delivery and select one-shot mode before changing the counter.
    write(register(LVT_TIMER_OFFSET), LVT_MASKED | u32::from(vector));
    write(register(DIVIDE_CONFIG_OFFSET), state.divide);
    write(register(INITIAL_COUNT_OFFSET), state.initial_count);
    state.configured = true;
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TIMER_VECTOR;
    use alloc::vec::Vec;

    const LAPIC_BASE: u64 = 0xFEE0_0000;

    fn local_apic(x2apic_active: bool) -> LocalApicInfo {
        LocalApicInfo {
            present: true,
            x2apic: true,
            x2apic_active,
            enabled: true,
            bootstrap_processor: true,
            physical_base: LAPIC_BASE,
        }
    }

    #[test]
    fn xapic_prepares_a_masked_timer_over_mmio() {
        let mut writes = Vec::new();
        let state = configure_lapic_timer(&local_apic(false), TIMER_VECTOR, |reg, value| {
            writes.push((reg, value));
        });
        assert!(state.configured && state.masked);
        assert_eq!(
            writes,
            [
                (LocalApicRegister::Mmio(LAPIC_BASE + 0x320), 0x10020),
                (LocalApicRegister::Mmio(LAPIC_BASE + 0x3e0), 0b1011),
                (LocalApicRegister::Mmio(LAPIC_BASE + 0x380), 100_000),
            ]
        );
    }

    #[test]
    fn active_x2apic_uses_msr_offsets() {
        let mut writes = Vec::new();
        let state = configure_lapic_timer(&local_apic(true), TIMER_VECTOR, |reg, value| {
            writes.push((reg, value));
        });
        assert!(state.configured && state.masked);
        assert_eq!(
            writes,
            [
                (LocalApicRegister::Msr(0x832), 0x10020),
                (LocalApicRegister::Msr(0x83e), 0b1011),
                (LocalApicRegister::Msr(0x838), 100_000),
            ]
        );
    }

    #[test]
    fn unavailable_timer_and_reserved_vectors_do_not_write_registers() {
        let no_write = |_, _| panic!("unavailable timer must not write a register");
        let mut apic = local_apic(true);
        for vector in [0, IRQ_BASE_VECTOR - 1, SPURIOUS_VECTOR] {
            assert!(!configure_lapic_timer(&apic, vector, no_write).configured);
        }
        apic.enabled = false;
        assert!(!configure_lapic_timer(&apic, TIMER_VECTOR, no_write).configured);
        apic = local_apic(false);
        apic.physical_base = 0;
        assert!(!configure_lapic_timer(&apic, TIMER_VECTOR, no_write).configured);
    }
}
