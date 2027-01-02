//! A short-lived EL0 address space for one activity event.
//! The APK contributes no instruction bytes. Only the linked DEX compiler
//! constructs an Image. The two kernel mappings are privileged at every
//! level. A private third branch contains only code and event-local slots.
use alloc::{boxed::Box, vec::Vec};
use core::{
    arch::asm,
    mem::{offset_of, size_of},
    ptr,
};
use orbita_apk::{
    Error,
    native::{self, Entry, Executor, Image, Slots, Trap},
};

const PAGE: usize = 4096;
const MAX_TEXT: usize = 4 << 20;
const CODE: u64 = 4 << 30;
const DATA: u64 = CODE + (6 << 20);
const SVC: u64 = 0x5600_004f; // EC=SVC64, IL=1, imm16=0x4f
const BAD: Error = Error::State;
const TABLE_PAGES: usize = 5;
const SLOTS: usize = TABLE_PAGES;
const TEXT: usize = SLOTS + 1;
const _: () = assert!(size_of::<Slots>() <= PAGE);

#[repr(C, align(4096))]
struct Page([u64; 512]);

// nG, AF, inner shareable, AttrIndx=0 normal memory, accessible from
// EL0, PXN. AP[2] additionally makes code read-only. UXN protects data.
const USER: u64 = (1 << 53) | 0x0f43;
const RX: u64 = USER | (1 << 7);
const RW: u64 = USER | (1 << 54);
const TABLE: u64 = 3;

#[derive(Default)]
#[repr(C)]
struct Reply {
    pc: u64,
    service: u64,
    steps: u64,
    syndrome: u64,
    address: u64,
}

// Shared exclusively with the return stub in activity.S.
const _: () = {
    assert!(offset_of!(Reply, pc) == 0);
    assert!(offset_of!(Reply, service) == 8);
    assert!(offset_of!(Reply, steps) == 16);
    assert!(offset_of!(Reply, syndrome) == 24);
    assert!(offset_of!(Reply, address) == 32);
    assert!(size_of::<Reply>() == 40);
};

unsafe extern "C" {
    static __l1: [u64; 512];
    fn arm_activity(root: u64, pc: u64, slots: u64, steps: u64, out: *mut Reply);
}

fn primary() -> bool {
    let core: u64;
    // SAFETY: executed in EL1 on the supported virt board.
    unsafe {
        asm!("mrs {}, mpidr_el1", out(reg) core, options(nomem, nostack, preserves_flags));
    }
    core & 0xff == 0
}

struct Space {
    // All pages have a single owner and outlive every user entry. No
    // slice or reference into the vector is held while EL0 can write it.
    pages: Vec<Page>,
    len: usize,
}

impl Space {
    fn new(code: &[u8]) -> Result<Self, Error> {
        if !primary() || code.is_empty() || code.len() > MAX_TEXT || !code.len().is_multiple_of(4) {
            return Err(BAD);
        }
        let count = code.len().div_ceil(PAGE);
        let mut pages = Vec::new();
        pages
            .try_reserve_exact(TEXT + count)
            .map_err(|_| Error::Limit)?;
        pages.resize_with(TEXT + count, || Page([0; 512]));
        let base = pages.as_ptr() as u64;
        let address = |n: usize| base + (n * PAGE) as u64;
        // SAFETY: boot freezes device and RAM mappings before the allocator
        // is brought up. Both use EL1-only blocks. No other roots are copied.
        unsafe {
            pages[0].0[0] = __l1[0];
            pages[0].0[1] = __l1[1];
        }
        pages[0].0[(CODE >> 30) as usize] = address(1) | TABLE;
        pages[1].0[0] = address(2) | TABLE;
        pages[1].0[1] = address(3) | TABLE;
        pages[1].0[3] = address(4) | TABLE;
        pages[4].0[0] = address(SLOTS) | RW;
        for i in 0..count {
            pages[2 + i / 512].0[i % 512] = address(TEXT + i) | RX;
        }
        let start = pages.as_mut_ptr().wrapping_add(TEXT).cast::<u8>();
        // SAFETY: the aligned contiguous allocation has count whole pages
        // for the copied image, with a zero-filled final tail. Publish the
        // new instructions before switching to the RX alias on this CPU.
        unsafe {
            ptr::copy_nonoverlapping(code.as_ptr(), start, code.len());
            let ctr: u64;
            asm!("mrs {}, ctr_el0", out(reg) ctr, options(nostack, preserves_flags));
            let line = 4usize << ((ctr >> 16) & 15);
            for offset in (0..count * PAGE).step_by(line) {
                asm!("dc cvau, {}", in(reg) start.add(offset), options(nostack, preserves_flags));
            }
            asm!(
                "dsb ish",
                "ic iallu",
                "dsb ish",
                "isb",
                options(nostack, preserves_flags)
            );
        }
        Ok(Self {
            pages,
            len: code.len(),
        })
    }

    fn call(&mut self, pc: u64, data: u64, remaining: u32) -> Reply {
        let mut out = Reply::default();
        // SAFETY: arm_activity saves SP_EL1, the kernel root and return
        // registers in privileged memory. The only resume path is the
        // lower EL synchronous vector. It restores TTBR0 and invalidates
        // translations before using out. No EL0 argument selects out.
        unsafe {
            arm_activity(
                self.pages.as_mut_ptr() as u64,
                pc,
                data,
                remaining.into(),
                &mut out,
            );
        }
        out
    }

    fn invoke(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap, Error> {
        if !primary()
            || entry.offset as usize >= self.len
            || entry.offset & 3 != 0
            || entry.steps == 0
            || entry.steps > native::MAX_EVENT_STEPS
        {
            return Err(BAD);
        }
        let input = self.pages.as_mut_ptr().wrapping_add(SLOTS).cast::<Slots>();
        // SAFETY: 4 KiB aligned, exclusively owned and large enough for
        // Slots. The only mapped RW page is initialized before every call.
        unsafe {
            input.write(*slots);
        }
        let out = self.call(CODE + u64::from(entry.offset), DATA, entry.steps);
        let next = out.pc.checked_sub(CODE).ok_or(BAD)?;
        if out.syndrome != SVC || next & 3 != 0 || next < 4 || next > self.len as u64 {
            return Err(BAD);
        }
        // SAFETY: user mode has finished and all u64 bit patterns are valid.
        // The compiler's reverse site table and slot tags are checked again
        // by the APK library before an event handler consumes any values.
        let output = self.pages.as_ptr().wrapping_add(SLOTS).cast::<Slots>();
        *slots = unsafe { output.read() };
        Ok(Trap {
            next,
            service: out.service,
            steps: out.steps,
        })
    }
}

struct Event {
    thread: core::num::NonZeroU64,
    space: Space,
    calls: u32,
    steps: u32,
}

fn begin(image: &Image) -> Result<Box<dyn Executor>, Error> {
    Ok(Box::new(Event {
        space: Space::new(image.code())?,
        thread: {
            use core::sync::atomic::{AtomicU64, Ordering};
            // Each private EL0 space has one synchronous thread on core 0.
            // A fresh identity cannot alias another event or leak a kernel VA.
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let id = NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| Error::Limit)?;
            core::num::NonZeroU64::new(id).ok_or(BAD)?
        },
        calls: 0,
        steps: 0,
    }))
}

impl Executor for Event {
    fn thread_id(&self) -> Option<core::num::NonZeroU64> {
        primary().then_some(self.thread)
    }

    fn available_processors(&self) -> Option<core::num::NonZeroU32> {
        core::num::NonZeroU32::new(super::smp::online_cores())
    }

    fn clock_ns(&self, source: native::Clock) -> Option<u64> {
        super::time::android_ns(source)
    }

    fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap, Error> {
        let trap = self.space.invoke(entry, slots)?;
        self.calls += 1;
        if let Ok(remaining) = u32::try_from(trap.steps) {
            self.steps += entry.steps.saturating_sub(remaining);
        }
        Ok(trap)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        log!(
            "ARM64 APK EL0 code={} calls={} steps={}",
            self.space.len,
            self.calls,
            self.steps
        );
    }
}

// Exercise the actual synchronous vector and both permission directions
// before registering the backend. No APK is involved in this boot check.
fn check() -> Result<(), Error> {
    let mut space = Space::new(&[
        0xe1, 0x09, 0x00, 0xd4, // svc #0x4f
        0x01, 0x00, 0x40, 0xf9, // ldr x1,[x0]
        0x01, 0x00, 0x00, 0xf9, // str x1,[x0]
        0xe1, 0x09, 0x00, 0xd4, // svc #0x4f
    ])?;
    let mut slots: Slots = [0; size_of::<Slots>() / size_of::<u64>()];
    let step = Entry {
        offset: 0,
        steps: 7,
    };
    let trap = space.invoke(step, &mut slots)?;
    if (trap.next, trap.service, trap.steps) != (4, 0, 7) {
        return Err(BAD);
    }
    let protected = space.pages.as_ptr() as u64;
    let read = space.call(CODE + 4, protected, 7);
    let write = space.call(CODE + 8, CODE, 7);
    let unmapped = space.call(CODE + 4, DATA + PAGE as u64, 7);
    let execute = space.call(DATA, DATA, 7);
    if read.syndrome >> 26 != 0x24
        || read.syndrome & 0x7f != 14
        || read.address != protected
        || write.syndrome >> 26 != 0x24
        || write.syndrome & 0x7f != 0x4f
        || write.address != CODE
        || unmapped.syndrome >> 26 != 0x24
        || unmapped.syndrome & 0x7f != 7
        || unmapped.address != DATA + PAGE as u64
        || execute.syndrome >> 26 != 0x20
        || execute.syndrome & 63 != 15
        || execute.address != DATA
        || space.invoke(step, &mut slots)?.next != 4
    {
        log!(
            "ARM64 APK protection mismatch read={:#x} write={:#x} unmapped={:#x} execute={:#x}",
            read.syndrome,
            write.syndrome,
            unmapped.syndrome,
            execute.syndrome
        );
        return Err(BAD);
    }
    Ok(())
}

pub(super) fn init() {
    match check() {
        Ok(()) => {
            native::register(begin);
            log!("ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok");
        }
        Err(_) => log!("ARM64 APK EL0 unavailable"),
    }
}
