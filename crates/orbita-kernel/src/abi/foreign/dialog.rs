//! An answered Windows message resumes the exact stopped SYSCALL. Keep
//! only checked user bytes and process metadata while the button is idle.
//! No CR3, borrowed pointer, AP worker or timer is held for an open dialog.
use super::{super::monotonic_ms, Process, cpu, map, native};
use alloc::boxed::Box;
use orbita_arch_x86_64::syscall::{self, ResumeFrame};
use native::DialogStep;
use orbita_compat::{DialogAnswer, Platform, Task};

pub(super) struct Pause {
    pub(super) pid: u32,
    process: Process,
    frame: ResumeFrame,
    pages: native::SavedPages,
    remaining: u64,
}

pub(super) type Answer = (DialogAnswer, Box<Pause>);

// Update the Win64 user frame only after validating a file-backed callback
// and creating its shadow space. Keep the import caller in kernel memory.
fn invoke(
    mut frame: ResumeFrame, rip: u64, rsp: u64, args: [u64; 4],
) -> ResumeFrame {
    frame.rip = rip;
    frame.rsp = rsp;
    [frame.rcx, frame.rdx, frame.r8, frame.r9] = args;
    frame
}

pub(super) fn dispatch(process: &mut Process, frame: ResumeFrame) -> bool {
    let Some(callbacks) = process.callbacks.as_mut() else { return false };
    let next = callbacks.dispatch(
        &mut process.memory, frame, frame.rax, frame.rip, frame.rsp,
        [frame.r10, frame.rdx, frame.r8, frame.r9],
    );
    let next = match next {
        Ok(None) => return false,
        Ok(Some(DialogStep::Invoke(caller, rip, rsp, args))) => invoke(caller, rip, rsp, args),
        Ok(Some(DialogStep::Return(mut caller, value))) => {
            caller.rax = value;
            caller
        }
        Ok(Some(DialogStep::Wait(caller, message))) => {
            process.question = Some(Box::new((message, caller)));
            super::stop(process, 126);
            return true;
        }
        Err(_) => {
            super::stop(process, 126);
            return true;
        }
    };
    // SAFETY: only the current private root can own an active callback.
    // The target is a checked user procedure or the exact saved import.
    unsafe { syscall::request_context_switch(&next) };
    true
}

pub(super) fn park(
    task: &Task,
    program: &native::Program<'_>,
    pid: u32,
    mut process: Process,
    end: u64,
) -> Result<(), &'static str> {
    let (message, mut frame) = *process.question.take().ok_or("run: missing dialog")?;
    let remaining = process.deadline.saturating_sub(end);
    let call = program.imports().get(frame.rax as usize).copied();
    let valid_call = match (message.form.is_some(), process.callbacks.is_some()) {
        (true, true) => call == Some(native::WinCall::Modal),
        (false, false) => call.is_some_and(native::WinCall::message_box),
        _ => return Err("run: mismatched Windows dialog"),
    };
    if process.platform != Platform::Windows
        || remaining == 0
        || process.root != cpu::read_cr3()
        || frame.cr3 != process.root
        || frame.rsp >= 1 << 47
        || !valid_call
        || program.gate_return(frame.rax) != Some(frame.rip)
        || frame.code32 != u64::from(program.ia32())
    {
        return Err("run: invalid Windows dialog frame");
    }
    let pages = native::SavedPages::capture(program, &process.memory.windows, &process.memory)
        .map_err(|_| "run: cannot save dialog memory")?;
    frame.cr3 = 0;
    process.root = 0;
    process.memory.root = 0;
    process.exit = None;
    process.deadline = 0;
    let bytes = pages.bytes();
    let calls = process.calls;
    task.park_dialog(
        message,
        Box::new(Pause {
            pid,
            process,
            frame,
            pages,
            remaining,
        }),
    )
    .map_err(|_| "run: dialog request closed")?;
    orbita_platform::log_line_fmt(format_args!(
        "native: Windows dialog parked pid={pid} calls={calls} saved_bytes={bytes}"
    ));
    Ok(())
}

pub(super) fn restore(
    root: u64,
    (answer, pause): Answer,
) -> Result<(Process, ResumeFrame), &'static str> {
    let Pause {
        pid,
        mut process,
        mut frame,
        pages,
        remaining,
    } = *pause;
    if cpu::read_cr3() != root || frame.cr3 != 0 || process.root != 0 {
        return Err("run: invalid dialog address space");
    }
    for region in process.memory.windows.blocks() {
        map(root, region.start, region.end - region.start, 0, &[], 3)?;
    }
    process.root = root;
    process.memory.root = root;
    frame.cr3 = root;
    pages
        .restore(&mut process.memory)
        .map_err(|_| "run: cannot restore dialog memory")?;
    match (answer, process.callbacks.as_mut()) {
        (button, None) => {
            frame.rax = button.message_result().ok_or("run: invalid message answer")?;
        }
        (DialogAnswer::Command { turn, id }, Some(callbacks)) => {
            let Ok(DialogStep::Invoke(caller, rip, rsp, args)) =
                callbacks.command(&mut process.memory, frame, frame.rsp, turn, id)
            else {
                return Err("run: invalid dialog command");
            };
            frame = invoke(caller, rip, rsp, args);
            if cfg!(feature = "test-kit") {
                orbita_platform::log_line_fmt(format_args!(
                    "native: USER32 command pid={pid} turn={turn} control={id}"
                ));
            }
        }
        _ => return Err("run: unexpected dialog answer"),
    }
    process.deadline = monotonic_ms().saturating_add(remaining);
    orbita_platform::log_line_fmt(format_args!(
        "native: Windows dialog resumed pid={pid} calls={}",
        process.calls
    ));
    Ok((process, frame))
}
