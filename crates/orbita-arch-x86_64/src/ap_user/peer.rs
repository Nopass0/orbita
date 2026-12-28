//! AP-local admission and hardware state for a single shared-root entry.
//! Nothing here calls the SDK dispatcher or looks at a user pointer.

use super::{GS_KERNEL, SLOTS, Stop, Switch, TIMER, Tables, run};
use crate::{cpu, msr, smp_ap, syscall::ResumeFrame, user_timer};
use core::{
    arch::{asm, x86_64::__cpuid},
    ptr,
    sync::atomic::{AtomicU8, Ordering},
};

const APIC_BASE: u32 = 0x1b;
const SYSENTER_CS: u32 = 0x174;
const EFER: u32 = 0xc000_0080;
const NXE: u64 = 1 << 11;
const FS_BASE: u32 = 0xc000_0100;
const GS_BASE: u32 = 0xc000_0101;
const TSC_AUX: u32 = 0xc000_0103;

const READY: u8 = 1;
const AUX: u8 = 2;
static FEATURES: [AtomicU8; SLOTS] = [const { AtomicU8::new(0) }; SLOTS];

fn extended_features() -> u32 {
    if __cpuid(0x8000_0000).eax < 0x8000_0001 {
        return 0;
    }
    __cpuid(0x8000_0001).edx
}

/// Whether RDTSCP or RDPID exposes IA32_TSC_AUX on the executing CPU.
pub fn has_tsc_aux() -> bool {
    extended_features() & (1 << 27) != 0 || (__cpuid(0).eax >= 7 && __cpuid(7).ecx & (1 << 22) != 0)
}

/// Static admission for a shared-root peer. This says nothing about the
/// current queue or slot owner. Disabled without the parallel-quantum feature.
pub fn peer_capable(slot: usize) -> bool {
    slot < smp_ap::online_workers() as usize
        && slot < SLOTS
        && FEATURES[slot].load(Ordering::Acquire) & READY != 0
        && user_timer::available()
}

fn supported(basic: u32, extended: u32, cr4: u64) -> bool {
    const REQUIRED: u32 = (1 << 4) | (1 << 5) | (1 << 9); // TSC, MSR, APIC
    const LONG_GATE: u32 = (1 << 11) | (1 << 20); // SYSCALL, NX
    // Four-level, untagged translations. No user GS writes, protection
    // keys or CET state outside the supported register image.
    const UNSUPPORTED: u64 = (1 << 12) | (1 << 16) | (1 << 17) | (1 << 22) | (1 << 23);
    basic & REQUIRED == REQUIRED && extended & LONG_GATE == LONG_GATE && cr4 & UNSUPPORTED == 0
}

fn xapic(base: u64, msr: u64) -> bool {
    // Hardware enabled in MMIO mode, matching the BSP's identity map.
    base != 0 && msr & !0xfff == base && msr & 0xc00 == 0x800
}

// Check that this processor's one-shot actually counts down. Interrupts
// remain masked throughout. Leave the startup registers as found.
unsafe fn timer_counts(base: u64) -> bool {
    const MASK: u32 = 1 << 16;
    let svr = (base + 0xf0) as *mut u32;
    let lvt = (base + 0x320) as *mut u32;
    let initial = (base + 0x380) as *mut u32;
    let current = (base + 0x390) as *const u32;
    unsafe {
        let saved = lvt.read_volatile();
        if saved & MASK == 0 || initial.read_volatile() != 0 {
            return false;
        }
        let enable = svr.read_volatile();
        svr.write_volatile(0x1ff);
        lvt.write_volatile(MASK | TIMER as u32);
        initial.write_volatile(u32::MAX);
        let mut advanced = false;
        for _ in 0..256 {
            let ticks = current.read_volatile();
            if ticks != 0 && ticks < u32::MAX {
                advanced = true;
                break;
            }
            core::hint::spin_loop();
        }
        initial.write_volatile(0);
        lvt.write_volatile(saved);
        svr.write_volatile(enable);
        advanced
    }
}

// SAFETY: called once at CPL0 on this unpublished AP after vector setup,
// with IF clear, a private worker slot and the startup LAPIC still idle.
pub(crate) unsafe fn initialize_peer(slot: usize) {
    let basic = __cpuid(1).edx;
    if !user_timer::available() || !supported(basic, extended_features(), cpu::read_cr4()) {
        return;
    }
    let base = user_timer::LAPIC.load(Ordering::Acquire);
    unsafe {
        if !xapic(base, msr::read(APIC_BASE))
            || (basic & (1 << 11) != 0 && msr::read(SYSENTER_CS) & 0xffff != 0)
            || !timer_counts(base)
        {
            return;
        }
    }
    let flags = READY | if has_tsc_aux() { AUX } else { 0 };
    FEATURES[slot].store(flags, Ordering::Release);
}

pub(super) fn valid_addresses(frame: &ResumeFrame, fs_base: u64) -> bool {
    const END: u64 = 1 << 47;
    frame.code32 == 0 && frame.rip < END && frame.rsp < END && fs_base < END
}

// The BSP checks mapping permissions and process ownership. Check the gate
// invariants here too, including IF for the one-shot and reserved MXCSR bits.
pub(super) fn valid_entry(frame: &ResumeFrame, fs_base: u64) -> bool {
    let mxcsr = u32::from_le_bytes(frame.fpu[24..28].try_into().unwrap());
    valid_addresses(frame, fs_base)
        && frame.cr3 != 0
        && frame.cr3 & !0x000f_ffff_ffff_f000 == 0
        && frame.rflags == (frame.rflags & 0xcd5) | 0x202
        && mxcsr & !0xffbf == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bases {
    efer: u64,
    fs: u64,
    gs: u64,
    kernel_gs: u64,
    aux: Option<u64>,
}

impl Bases {
    unsafe fn read(aux: bool) -> Self {
        unsafe {
            Self {
                efer: msr::read(EFER),
                fs: msr::read(FS_BASE),
                gs: msr::read(GS_BASE),
                kernel_gs: msr::read(GS_KERNEL),
                aux: aux.then(|| msr::read(TSC_AUX)),
            }
        }
    }

    fn user(self, fs: u64, area: u64) -> Self {
        Self {
            efer: self.efer | NXE,
            fs,
            gs: 0,
            kernel_gs: area,
            aux: self.aux.map(|_| 1),
        }
    }

    unsafe fn write(self) {
        unsafe {
            msr::write(EFER, self.efer);
            msr::write(FS_BASE, self.fs);
            msr::write(GS_BASE, self.gs);
            msr::write(GS_KERNEL, self.kernel_gs);
            if let Some(aux) = self.aux {
                msr::write(TSC_AUX, aux);
            }
        }
    }
}

// MOV to FS/GS may change the hidden base as well. Always restore the
// selectors first and then the MSRs, also after a user exception.
struct Segments {
    ds: u16,
    es: u16,
    ss: u16,
    fs: u16,
    gs: u16,
}

impl Segments {
    unsafe fn read() -> Self {
        let (ds, es, ss, fs, gs);
        unsafe {
            asm!(
                "mov {ds:x}, ds", "mov {es:x}, es", "mov {ss:x}, ss",
                "mov {fs:x}, fs", "mov {gs:x}, gs",
                ds = out(reg) ds, es = out(reg) es, ss = out(reg) ss,
                fs = out(reg) fs, gs = out(reg) gs,
                options(nostack, preserves_flags)
            );
        }
        Self { ds, es, ss, fs, gs }
    }

    unsafe fn restore(self) {
        unsafe {
            asm!(
                "mov ds, {ds:x}", "mov es, {es:x}", "mov ss, {ss:x}",
                "mov fs, {fs:x}", "mov gs, {gs:x}",
                ds = in(reg) self.ds, es = in(reg) self.es, ss = in(reg) self.ss,
                fs = in(reg) self.fs, gs = in(reg) self.gs,
                options(nostack, preserves_flags)
            );
        }
    }
}

// SAFETY: the AP passed admission, owns these tables and the private gate,
// and has installed STAR/LSTAR/FMASK and EFER.SCE. No Rust TLS on a worker.
pub(super) unsafe fn enter(
    slot: usize,
    lapic: u64,
    tables: *mut Tables,
    state: &mut Switch,
    fs_base: u64,
) -> (Stop, u64) {
    let aux = FEATURES[slot].load(Ordering::Acquire) & AUX != 0;
    unsafe {
        let bases = Bases::read(aux);
        let selectors = Segments::read();
        let cr2 = cpu::read_cr2();
        // This gate handles only 64-bit SYSCALL. As on the BSP, the STAR
        // selector value does not require a usable compatibility descriptor.
        let compat = ptr::addr_of_mut!((*tables).gdt[3]);
        let previous = compat.read_volatile();
        compat.write_volatile(0);
        asm!("xor eax, eax", "mov fs, ax", "mov gs, ax", out("eax") _, options(nostack));
        bases.user(fs_base, ptr::from_mut(state) as u64).write();

        // All three stops unwind through the same assembly epilogue,
        // which restores kernel CR3 and the kernel vector image first.
        let reason = run(lapic, state);
        let fs = msr::read(FS_BASE);
        compat.write_volatile(previous);
        selectors.restore();
        bases.write();
        asm!("mov cr2, {}", in(reg) cr2, options(nostack, preserves_flags));
        (reason, fs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ap_user::initial;

    #[test]
    fn admission_requires_a_local_xapic_nx_and_matching_register_state() {
        let basic = 0x230;
        let extended = 0x10_0800;
        assert!(supported(basic, extended, 0x668));
        assert!(supported(basic, extended, 0x40668));
        for missing in [4, 5, 9] {
            assert!(!supported(basic & !(1 << missing), extended, 0x668));
        }
        for missing in [11, 20] {
            assert!(!supported(basic, extended & !(1 << missing), 0x668));
        }
        for extra in [12, 16, 17, 22, 23] {
            assert!(!supported(basic, extended, 0x668 | (1 << extra)));
        }
        let base = 0xfee0_0000;
        assert!(xapic(base, base | 0x800));
        assert!(!xapic(base, base));
        assert!(!xapic(base, base | 0xc00));
        assert!(!xapic(base + 4096, base | 0x800));
        assert!(!xapic(0, 0x800));
        assert!(!peer_capable(SLOTS));
    }

    #[test]
    fn masked_timer_probe_leaves_idle_and_busy_registers_intact() {
        for (lvt, initial, current, expected) in [
            (0x1_00ef, 0, u32::MAX - 5, true),
            (0x1_00ef, 0, 0, false),
            (0x1_00ef, 0, u32::MAX, false),
            (0x1_00ef, 2, 7, false),
            (0xef, 0, 7, false),
        ] {
            let mut registers = [0u32; 256];
            registers[0xf0 / 4] = 0xff;
            registers[0x320 / 4] = lvt;
            registers[0x380 / 4] = initial;
            registers[0x390 / 4] = current;
            let before = registers;
            // SAFETY: the register offsets are within this private fixture.
            let ok = unsafe { timer_counts(registers.as_mut_ptr() as u64) };
            assert_eq!(ok, expected);
            assert_eq!(registers, before);
        }
    }

    #[test]
    fn each_entry_gets_its_own_tls_and_private_swapgs_area() {
        for aux in [None, Some(0), Some(0x1234)] {
            let kernel = Bases {
                efer: 0x501,
                fs: 0x1234_0000,
                gs: 0x5678_0000,
                kernel_gs: 0x9999_0000,
                aux,
            };
            let a = kernel.user(0x1000, 0x8000);
            let b = kernel.user(0x2000, 0x9000);
            assert_eq!((a.fs, a.gs, a.kernel_gs), (0x1000, 0, 0x8000));
            assert_eq!((b.fs, b.gs, b.kernel_gs), (0x2000, 0, 0x9000));
            assert_eq!(a.efer, 0xd01);
            assert_eq!(a.aux, aux.map(|_| 1));
            assert_eq!(kernel.aux, aux);
            assert_eq!(kernel.efer, 0x501);
            assert_eq!(kernel.user(0, 0x8000).fs, 0);
        }
    }

    #[test]
    fn malformed_entry_cannot_disable_the_timer_or_fault_the_gate() {
        let valid = initial(0x1000, 0x8000, 0x9000);
        assert!(valid_entry(&valid, 0));
        assert!(valid_entry(&valid, 0xc000));
        assert!(!valid_entry(&valid, 1 << 47));
        for root in [0, 1, 0x1001, 1 << 52, 1 << 63] {
            assert!(!valid_entry(&ResumeFrame { cr3: root, ..valid }, 0));
        }
        for flags in [0, 2, 0x302, 0x3202, 0x4202] {
            assert!(!valid_entry(
                &ResumeFrame {
                    rflags: flags,
                    ..valid
                },
                0
            ));
        }
        assert!(valid_entry(
            &ResumeFrame {
                rflags: 0xed7,
                ..valid
            },
            0
        ));
        assert!(!valid_entry(&ResumeFrame { code32: 1, ..valid }, 0));
        let mut bad_fx = valid;
        bad_fx.fpu[27] = 0x80;
        assert!(!valid_entry(&bad_fx, 0));
    }
}
