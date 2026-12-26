//! Same-root replies for Linux calls with no external effects. Returning
//! false leaves all user registers, mappings and the parent's FS untouched.
use super::{CloneFrames, IA32_FS_BASE, Return, msr, syscall};
use core::ptr;
use orbita_abi::context::{FIXED_BASE, FIXED_END, HIGH, LOW, linux::Reply};
use orbita_mm::paging::sparse;

fn output(root: u64, at: u64, bytes: &[u8]) -> bool {
    if !sparse::writable(&CloneFrames::new(), root, at, bytes.len() as u64) {
        return false;
    }
    // SAFETY: every destination page belongs to this stopped process and
    // permits user writes. The source is on the BSP's private stack. No AP
    // executes this root and no page table update is allowed while stopped.
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len()) };
    true
}

#[cfg(target_os = "uefi")]
fn random(root: u64, at: u64, len: usize) -> bool {
    use zeroize::Zeroize;
    let mut scratch = [0; orbita_abi::nr::RANDOM_MAX];
    let Some(bytes) = scratch.get_mut(..len) else {
        return false;
    };
    let written = getrandom::getrandom(bytes).is_ok() && output(root, at, bytes);
    bytes.zeroize();
    written
}

#[cfg(not(target_os = "uefi"))]
fn random(_: u64, _: u64, _: usize) -> bool {
    false
}

fn service(state: &mut Return) -> Option<()> {
    let labels = state.local?;
    if state.remaining == 0 {
        return None;
    }
    let mut frame = syscall::captured_frame();
    let root = frame.cr3;
    if root != state.caller.cr3
        || !((LOW..HIGH).contains(&frame.rip) || (FIXED_BASE..FIXED_END).contains(&frame.rip))
        || !(LOW..=HIGH).contains(&frame.rsp)
    {
        return None;
    }
    let op = labels.reply(
        frame.rax,
        [frame.rdi, frame.rsi, frame.rdx],
        super::super::monotonic_ms,
    )?;
    frame.rax = match op {
        Reply::Value(value) => value,
        Reply::SetFs(value) => {
            // SAFETY: only zero or a low canonical user address is eligible.
            // Every stop, including a fatal fault, restores the caller's FS.
            unsafe { msr::write(IA32_FS_BASE, value) };
            0
        }
        Reply::GetFs(at) => {
            // SAFETY: stopped context's FS base, not the supervisor's.
            let value = unsafe { msr::read(IA32_FS_BASE) };
            output(root, at, &value.to_le_bytes()).then_some(0)?
        }
        Reply::Time { at, seconds, nanos } => {
            let mut out = [0; 16];
            out[..8].copy_from_slice(&seconds.to_le_bytes());
            out[8..].copy_from_slice(&nanos.to_le_bytes());
            output(root, at, &out).then_some(0)?
        }
        Reply::Random { at, len } => random(root, at, len).then_some(len as u64)?,
    };
    state.remaining -= 1;
    frame.rflags = (frame.rflags & 0xcd5) | 0x202;
    // SAFETY: the CPU captured this same user frame in the private root.
    // No mapping, privilege or ownership changed. Pending timer interrupts
    // are enabled on return just as on the original CONTEXT_RUN.
    unsafe { syscall::request_context_switch(&frame) };
    #[cfg(feature = "test-kit")]
    {
        use core::sync::atomic::{AtomicU64, Ordering};
        static HANDLED: AtomicU64 = AtomicU64::new(0);
        let n = HANDLED.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if n == 1 || n >= 1024 && n.is_power_of_two() {
            orbita_platform::log_line_fmt(format_args!("native: Linux local replies={n}"));
        }
    }
    Some(())
}

pub(super) fn reply() -> bool {
    if !super::ACTIVE.load(core::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    super::RETURN.lock().as_mut().and_then(service).is_some()
}
