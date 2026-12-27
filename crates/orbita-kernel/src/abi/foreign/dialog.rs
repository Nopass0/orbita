//! An answered Windows message resumes the exact stopped SYSCALL. Keep
//! only checked user bytes and process metadata while the button is idle.
//! No CR3, borrowed pointer, AP worker or timer is held for an open dialog.
use super::{super::monotonic_ms, Process, cpu, map, native};
use alloc::boxed::Box;
use orbita_arch_x86_64::syscall::ResumeFrame;
use orbita_compat::{DialogAnswer, Platform, Task};

pub(super) struct Pause {
    pub(super) pid: u32,
    process: Process,
    frame: ResumeFrame,
    pages: native::SavedPages,
    remaining: u64,
}

pub(super) type Answer = (DialogAnswer, Box<Pause>);

pub(super) fn park(
    task: &Task,
    program: &native::Program<'_>,
    pid: u32,
    mut process: Process,
    end: u64,
) -> Result<(), &'static str> {
    let (message, mut frame) = *process.question.take().ok_or("run: missing dialog")?;
    let remaining = process.deadline.saturating_sub(end);
    if process.platform != Platform::Windows
        || remaining == 0
        || process.root != cpu::read_cr3()
        || frame.cr3 != process.root
        || frame.rsp >= 1 << 47
        || program.imports().get(frame.rax as usize) != Some(&native::WinCall::Message)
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
    frame.rax = match answer {
        DialogAnswer::Ok => 1,
        DialogAnswer::Cancel => 2,
        _ => return Err("run: unexpected dialog answer"),
    };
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
    process.deadline = monotonic_ms().saturating_add(remaining);
    orbita_platform::log_line_fmt(format_args!(
        "native: Windows dialog resumed pid={pid} calls={}",
        process.calls
    ));
    Ok((process, frame))
}
