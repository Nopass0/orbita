//! Optional single-CPU test lease. Only the build-pinned package can activate
//! the alternate test path. This is not a general scheduler or public ABI.
use core::{num::NonZeroU64, sync::atomic::{AtomicU64, Ordering}};
use orbita_arch_x86_64::{resume_draft::{SuspendedReturn, UserRegions}, syscall::resume_probe};
use orbita_abi::{AbiStatus, SyscallReq};
use orbita_desktop::surface_boot_fixture::{BootFixture, PIXELS};
use spin::Mutex;
use orbita_fs::MemoryVolume;

const EXPECTED: &[u8] = include_bytes!(env!("ORBITA_SURFACE_FIXTURE_ELF"));
/// Experimental opcode, private to the pinned startup proof and feature-off absent.
pub(crate) const SUBMIT_OP: u64 = 0x1003;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
static STAGING: Mutex<Option<Submission>> = Mutex::new(None);

#[cfg(feature = "surface-live-key-probe")]
pub(crate) const TAKE_KEY_OP: u64 = 0x1004;

// The outer None is unarmed. The inner None is an empty read in the
// currently running pinned fixture. No guest address is accepted.
#[cfg(feature = "surface-live-key-probe")]
static KEY_REPLY: Mutex<Option<Option<char>>> = Mutex::new(None);

/// Consume the one printable value for this pinned interval. A second call
/// returns zero; a call outside the armed lease returns Unsupported.
#[cfg(feature = "surface-live-key-probe")]
pub(super) fn take_key(req: SyscallReq) -> u64 {
    if !super::RING3_EXEC.load(Ordering::Relaxed) {
        return AbiStatus::Unsupported as u64;
    }
    if [req.a1, req.a2, req.a3, req.a4] != [0; 4] {
        return AbiStatus::InvalidArgument as u64;
    }
    KEY_REPLY.lock().as_mut().map_or(AbiStatus::Unsupported as u64, |slot|
        slot.take().map_or(0, |c| u64::from(u32::from(c))))
}

struct Submission {
    owner: NonZeroU64,
    frame: Option<[u8; PIXELS]>,
}

impl Submission {
    fn store(&mut self, frame: [u8; PIXELS]) -> Result<(), AbiStatus> {
        if self.frame.is_some() || !frame.iter().all(|b| matches!(b, b'0'..=b'3')) {
            return Err(AbiStatus::InvalidArgument);
        }
        self.frame = Some(frame);
        Ok(())
    }
}

/// Copy one entire frame for the already-active guest generation. Only
/// the feature-gated, pinned ring-3 pilot arms the slot before entering.
pub(super) fn submit(req: SyscallReq) -> u64 {
    if !super::RING3_EXEC.load(Ordering::Relaxed) {
        return AbiStatus::Unsupported as u64;
    }
    let mut staging = STAGING.lock();
    let Some(frame) = staging.as_mut() else { return AbiStatus::Unsupported as u64 };
    if req.a2 != PIXELS as u64 || req.a3 != 0 || req.a4 != 0
        || !super::user_range_ok(req.a1, req.a2)
    {
        return AbiStatus::InvalidArgument as u64;
    }
    // SAFETY: the full fixed buffer was checked in the current pinned
    // synchronous mapping. Bytes are copied and no guest pointer is kept.
    let indices = unsafe { (req.a1 as *const [u8; PIXELS]).read_unaligned() };
    frame.store(indices).map_or_else(|err| err as u64, |()| 0)
}

/// A suspended, single-use execution context on the original user mapping.
pub(crate) struct Lease(NonZeroU64, SuspendedReturn);

/// Start one checked test fixture from the installed package. Borrow the
/// bounded ELF from FS and match it to the one embedded by the test build.
pub(crate) fn start(fs: &MemoryVolume) -> Option<(Lease, BootFixture)> {
    let inode = fs.resolve_regular_file("/apps/surface-pilot.orbpkg").ok()?;
    let raw = fs.regular_file_range(inode, 0, EXPECTED.len().checked_add(4096)?).ok()?;
    let app = orbita_process::OrbExec::parse(raw).ok()?;
    if app.name() != "surface-pilot" || app.payload() != EXPECTED {
        return None;
    }
    if !crate::paging_setup::app_region_is_user() || !super::ABI_FS.load(Ordering::Relaxed).is_null() {
        return None;
    }

    let rip = super::load_elf(EXPECTED).ok()?;
    let stack = super::USER_STACK_TOP;
    let regions = UserRegions::new(
        super::APP_LOAD_BASE..orbita_abi::APP_IMAGE_LIMIT,
        stack - 65536..stack + 8,
    ).ok()?;
    super::STDOUT.lock().clear();
    super::READ_DESCRIPTORS.lock().clear();
    super::REPORTED_EXIT.store(i32::MIN, Ordering::Relaxed);
    let owner = NonZeroU64::new(NEXT_OWNER.try_update(
        Ordering::Relaxed, Ordering::Relaxed, |value| value.checked_add(1),
    ).ok()?)?;
    if STAGING.lock().is_some() || !crate::paging_setup::enter_user_address_space() { return None; }
    *STAGING.lock() = Some(Submission { owner, frame: None });
    super::RING3_EXEC.store(true, Ordering::Relaxed);
    // SAFETY: the GUI only invokes this at startup on the configured single
    // CPU with the exact trusted payload, while no other guest can be loaded.
    let frame = unsafe { resume_probe::pause(&regions, rip, stack) };
    super::RING3_EXEC.store(false, Ordering::Relaxed);
    crate::paging_setup::restore_kernel_address_space();
    orbita_arch_x86_64::cpu::enable_interrupts();
    super::STDOUT.lock().clear();
    let staged = STAGING.lock().take();
    let mut lease = Lease(owner, SuspendedReturn::new(owner, frame?));
    let surface = staged.filter(|stage| stage.owner == owner)
        .and_then(|stage| stage.frame)
        .and_then(|indices| BootFixture::from_indices(owner, &indices));
    if let Some(surface) = surface {
        orbita_platform::log_line("surface-live-pilot: binary submission accepted; suspended before presentation");
        orbita_platform::log_line("surface-live-pilot: suspended before presentation");
        Some((lease, surface))
    } else {
        // The pinned fixture may complete even if presentation failed. Do
        // not leave the architecture probe armed for another process.
        let _ = lease.resume(None);
        None
    }
}

impl Lease {
    /// Resume the same pinned mapping once, returning its explicit exit code.
    /// Neither filesystem access nor installation is enabled during the lease.
    pub(crate) fn resume(&mut self, input: Option<char>) -> Option<i32> {
        #[cfg(not(feature = "surface-live-key-probe"))]
        let _ = input;
        let frame = self.1.take(self.0).ok()?;
        if !crate::paging_setup::enter_user_address_space() {
            // SAFETY: this is the sole suspended fixture and nothing ran.
            unsafe { resume_probe::discard_suspension(); }
            return None;
        }
        super::RING3_EXEC.store(true, Ordering::Relaxed);
        // SAFETY: only this lease can be resumed; GUI withheld application
        // input since the pause and has not installed any other mapping.
        #[cfg(feature = "surface-live-key-probe")]
        { *KEY_REPLY.lock() = Some(input.filter(|c| !c.is_control())); }
        let code = unsafe { resume_probe::finish(frame) };
        super::RING3_EXEC.store(false, Ordering::Relaxed);
        #[cfg(feature = "surface-live-key-probe")]
        let consumed = KEY_REPLY.lock().take() == Some(None);
        crate::paging_setup::restore_kernel_address_space();
        orbita_arch_x86_64::cpu::enable_interrupts();
        super::READ_DESCRIPTORS.lock().clear();
        let lines: alloc::vec::Vec<_> = super::STDOUT.lock().drain(..).collect();
        let reported = super::REPORTED_EXIT.load(Ordering::Relaxed);
        // Like exec_native, use the explicit SDK report for the numeric
        // exit. The architecture return is only the normal/fault gate.
        const RESUMED: &str = "surface-live-pilot: guest resumed its original main";
        #[cfg(not(feature = "surface-live-key-probe"))]
        let valid = matches!(lines.as_slice(), [line] if line == RESUMED);
        #[cfg(feature = "surface-live-key-probe")]
        let valid = {
            const INPUT_GUARD: &str =
                "surface-live-pilot: input armed only on resume; bad argument rejected";
            consumed && match input {
                Some(c) => matches!(lines.as_slice(), [guard, key, line] if guard == INPUT_GUARD
                    && key == &alloc::format!(
                        "surface-live-pilot: guest consumed key scalar={}", u32::from(c))
                    && line == RESUMED),
                None => matches!(lines.as_slice(), [guard, key, line] if guard == INPUT_GUARD
                    && key == "surface-live-pilot: guest had no key" && line == RESUMED),
            }
        };
        (code.is_some_and(|value| value != orbita_arch_x86_64::syscall::FAULT_KILL_SENTINEL)
            && reported == 41 && valid).then_some(reported)
    }
}
