//! On a matching read the syscall handler only marks FILE_REQUEST.
//! I/O runs after returning to the kernel's foreground owner, with
//! the process slot empty and no borrowed user slice across a transfer.
use super::{ACTIVE, Action, Ordering, PROCESS, Platform, cpu, desktop, resume_console, snapshot, syscall};

fn owner(root: u64) -> bool {
    cpu::read_cr3() == root && !syscall::switch_pending() && !syscall::ring3_active()
        && ACTIVE.load(Ordering::Relaxed) && desktop::stack_bsp()
}

pub(super) fn serve(root: u64) -> Result<(), u64> {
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
        let action = process.console.desktop_disk_read(&mut process.memory, frame.rax, args);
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
