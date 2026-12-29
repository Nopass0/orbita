//! On a matching read the syscall handler only marks FILE_REQUEST.
//! I/O runs after returning to the kernel's foreground owner, with
//! the process slot empty and no borrowed user slice across a transfer.
use super::{ACTIVE, Action, Ordering, PROCESS, Platform, cpu, desktop, resume_console, snapshot, syscall};

pub(super) fn owner(root: u64) -> bool {
    cpu::read_cr3() == root && !syscall::switch_pending() && !syscall::ring3_active()
        && ACTIVE.load(Ordering::Relaxed) && desktop::stack_bsp()
}

pub(super) fn serve(
    root: u64,
    #[cfg(feature = "desktop-source-reader-root")] guard: &super::Root,
) -> Result<(), u64> {
    // Recheck the same typed owner on both sides of every disk transfer.
    #[cfg(feature = "desktop-source-reader-root")]
    let owner = |at| owner(at) && guard.owns_reader(at);
    let fault = syscall::FAULT_KILL_SENTINEL;
    if !owner(root) {
        return Err(fault);
    }
    let mut frame = syscall::captured_frame();
    if frame.cr3 != root || frame.rip >= 1 << 47 || frame.rsp >= 1 << 47
        || frame.code32 != 0 || snapshot(frame).fs >= 1 << 47
    {
        return Err(fault);
    }
    // The foreground kernel entry is exclusive. No user code or scheduler
    // switch runs between this take and the restoration below.
    let mut process = PROCESS.lock().take().ok_or(fault)?;
    let valid = process.root == root && process.memory.root == root
        && process.platform == Platform::Linux && process.linux.is_none()
        && process.question.is_none() && process.exit.is_none()
        && process.callbacks.is_none() && process.console.desktop_disk_request(frame.rax);
    let mut outcome = Err(fault);
    if valid {
        let args = [frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9];
        #[cfg(feature = "desktop-source-reader-root")]
        let destination = &mut super::reader_root::Destination {
            guard,
            root,
            memory: &mut process.memory,
        };
        #[cfg(not(feature = "desktop-source-reader-root"))]
        let destination = &mut process.memory;
        let action = process.console.desktop_disk_read(destination, frame.rax, args);
        if let Action::Resume(value) = action
            && value == args[2] && owner(root) && process.memory.windows.valid()
        {
            frame.rax = value;
            if resume_console(&process, &frame) {
                outcome = Ok(());
            }
        }
    }
    *PROCESS.lock() = Some(process);
    outcome
}
