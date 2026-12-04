//! Optional single-CPU test lease. Only the build-pinned package can activate
//! the alternate test path. This is not a general scheduler or public ABI.
use core::{num::NonZeroU64, sync::atomic::Ordering};
use orbita_arch_x86_64::{resume_draft::{SuspendedReturn, UserRegions}, syscall::resume_probe};
use orbita_desktop::surface_boot_fixture::BootFixture;
use orbita_fs::MemoryVolume;

const EXPECTED: &[u8] = include_bytes!(env!("ORBITA_SURFACE_FIXTURE_ELF"));
const OWNER: NonZeroU64 = NonZeroU64::MIN;

/// A suspended, single-use execution context on the original user mapping.
pub(crate) struct Lease(SuspendedReturn);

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
    if !crate::paging_setup::enter_user_address_space() { return None; }
    super::RING3_EXEC.store(true, Ordering::Relaxed);
    // SAFETY: the GUI only invokes this at startup on the configured single
    // CPU with the exact trusted payload, while no other guest can be loaded.
    let frame = unsafe { resume_probe::pause(&regions, rip, stack) };
    super::RING3_EXEC.store(false, Ordering::Relaxed);
    crate::paging_setup::restore_kernel_address_space();
    orbita_arch_x86_64::cpu::enable_interrupts();
    let lines: alloc::vec::Vec<_> = super::STDOUT.lock().drain(..).collect();
    let mut lease = Lease(SuspendedReturn::new(OWNER, frame?));
    let surface = match lines.as_slice() { [record] => BootFixture::from_record(record), _ => None };
    if let Some(surface) = surface {
        orbita_platform::log_line("surface-live-pilot: suspended before presentation");
        Some((lease, surface))
    } else {
        // The pinned fixture may complete even if presentation failed. Do
        // not leave the architecture probe armed for another process.
        let _ = lease.resume();
        None
    }
}

impl Lease {
    /// Resume the same pinned mapping once, returning its explicit exit code.
    /// Neither filesystem access nor installation is enabled during the lease.
    pub(crate) fn resume(&mut self) -> Option<i32> {
        let frame = self.0.take(OWNER).ok()?;
        if !crate::paging_setup::enter_user_address_space() {
            // SAFETY: this is the sole suspended fixture and nothing ran.
            unsafe { resume_probe::discard_suspension(); }
            return None;
        }
        super::RING3_EXEC.store(true, Ordering::Relaxed);
        // SAFETY: only this lease can be resumed; GUI withheld application
        // input since the pause and has not installed any other mapping.
        let code = unsafe { resume_probe::finish(frame) };
        super::RING3_EXEC.store(false, Ordering::Relaxed);
        crate::paging_setup::restore_kernel_address_space();
        orbita_arch_x86_64::cpu::enable_interrupts();
        super::READ_DESCRIPTORS.lock().clear();
        let lines: alloc::vec::Vec<_> = super::STDOUT.lock().drain(..).collect();
        let reported = super::REPORTED_EXIT.load(Ordering::Relaxed);
        // Like exec_native, use the explicit SDK report for the numeric
        // exit. The architecture return is only the normal/fault gate.
        (code.is_some_and(|value| value != orbita_arch_x86_64::syscall::FAULT_KILL_SENTINEL)
            && reported == 41
            && matches!(lines.as_slice(), [line] if line == "surface-live-pilot: guest resumed its original main")).then_some(reported)
    }
}
