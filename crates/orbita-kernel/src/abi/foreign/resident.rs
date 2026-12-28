//! A preemptible, unprivileged static worker. The desktop job owns all of
//! its state while parked. No secondary SDK application occupies its root.
use super::super::{REPORTED_EXIT, script};
use super::*;
use alloc::boxed::Box;

const READ: u64 = 0x4f52_0000 | nr::SCRIPT_READ;
const WRITE: u64 = 0x4f52_0000 | nr::SCRIPT_WRITE;

/// The only extra calls are private complete-message operations. Cloning
/// and file-backed access are unavailable in this single-threaded role.
pub(super) fn intercept(process: &mut Process, mut frame: ResumeFrame) -> bool {
    use orbita_process::worker::Channel;

    let value = match (&process.role, frame.rax) {
        (Role::Document(budget), READ | WRITE) => {
            let op = if frame.rax == READ {
                nr::SCRIPT_READ
            } else {
                nr::SCRIPT_WRITE
            };
            let Some(result) =
                script::direct(op, frame.rdi, frame.rsi, &mut process.memory, budget)
            else {
                // A pending read has parked this caller. A resumed caller
                // repeats the call with a new checked destination.
                return true;
            };
            result
        }
        (role, number) => {
            let channel = match role {
                Role::Script => Channel::Terminal,
                Role::Document(_) => Channel::Document,
                Role::Program => return false,
            };
            match channel.syscall(number, frame.rdi) {
                Ok(()) => return false,
                Err(errno) => errno as u64,
            }
        }
    };
    frame.rax = value;
    // SAFETY: dispatch validated the user frame and the syscall changed
    // neither the current root nor its translations.
    unsafe { syscall::request_context_switch(&frame) };
    true
}

pub(in crate::abi) struct Resident {
    source: scheduler::ScriptSource,
    quota: native::ScriptQuota,
    stack: native::Stack,
    process: Option<Box<Process>>,
    fs: u64,
    started: bool,
    entry: u64,
}

impl Resident {
    pub(in crate::abi) fn new(
        source: scheduler::ScriptSource,
        startup: &Startup,
        quota: native::ScriptQuota,
    ) -> Option<Self> {
        if __cpuid(0x80000000).eax < 0x80000001 || __cpuid(0x80000001).edx & (1 << 20) == 0 {
            return None;
        }
        let p = native::image::read(source.bytes()).ok()?;
        if p.platform() != Platform::Linux || !p.imports().is_empty() {
            return None;
        }
        let mut seed = [0; 16];
        if !random(&mut seed) {
            return None;
        }
        let stack = p
            .stack(
                &startup.arguments,
                &startup.environment,
                startup.uid,
                startup.gid,
                Some(seed),
            )
            .ok()?;
        let process = Box::new(Process {
            root: 0,
            platform: Platform::Linux,
            console: Console::new(&p, startup.pid, startup.uid, startup.gid),
            linux: Some(Linux::new(startup.pid, b"/pkg/v8-engine.orbimg", b"/")),
            peak_threads: 1,
            unknown: 0,
            memory: Memory {
                #[cfg(feature = "test-v2-stack")]
                stack_pages: None,
                fixed: p.address_space(),
                heap: Heap::default(),
                windows: native::WinHeap::default(),
                root: 0,
            },
            calls: 0,
            deadline: 0,
            exit: None,
            question: None,
            callbacks: None,
            role: Role::Document(Default::default()),
        });
        let entry = p.entry();
        drop(p);
        Some(Self {
            source,
            quota,
            stack,
            process: Some(process),
            fs: 0,
            started: false,
            entry,
        })
    }

    pub(in crate::abi) fn entry(&self) -> u64 {
        self.entry
    }

    /// The private root is owned by a local desktop job. The scheduler has
    /// already switched CR3 and will park or reclaim this root on return.
    pub(in crate::abi) fn run(&mut self, root: u64, next: Option<ResumeFrame>) -> u64 {
        if !scheduler::owns_context(root) || cpu::read_cr3() != root || syscall::switch_pending() {
            return syscall::FAULT_KILL_SENTINEL;
        }
        // SAFETY: BSP-only desktop slice. Keep execute-disable enabled
        // until all user instructions and mapping edits have completed.
        let (efer, fs, gs) = unsafe {
            let saved = (msr::read(EFER), msr::read(FS_BASE), msr::read(GS_BASE));
            msr::write(EFER, saved.0 | NXE);
            msr::write(FS_BASE, self.fs);
            msr::write(GS_BASE, 0);
            saved
        };
        let result = self.slice(root, next);
        // SAFETY: no AP has access to this job. User TLS is retained per
        // document, and the BSP's exact register state is restored.
        unsafe {
            self.fs = msr::read(FS_BASE);
            msr::write(FS_BASE, fs);
            msr::write(GS_BASE, gs);
            msr::write(EFER, efer);
        }
        result.unwrap_or(syscall::FAULT_KILL_SENTINEL)
    }

    fn slice(&mut self, root: u64, next: Option<ResumeFrame>) -> Option<u64> {
        let frame = if self.started {
            let f = next?;
            if f.cr3 != root || f.rip >= 1 << 47 || f.rsp >= 1 << 47 {
                return None;
            }
            f
        } else {
            scheduler::start_script_image(root, &self.source, self.quota)?;
            let program = native::image::read(self.source.bytes()).ok()?;
            let frame = install(root, &program, &self.stack, STACK_SIZE)
                .map_err(|why| {
                    orbita_platform::log_line(why);
                })
                .ok()?;
            scheduler::seal_script_image(root)?;
            self.started = true;
            orbita_platform::log_line("desktop: v8 direct image entered");
            frame
        };
        let mut state = self.process.take()?;
        state.root = root;
        state.memory.root = root;
        let Role::Document(budget) = &mut state.role else {
            return None;
        };
        budget.enter(super::super::monotonic_ms());
        *PROCESS.lock() = Some(*state);
        ACTIVE.store(true, Ordering::Relaxed);
        syscall::request_switch(&frame);
        // SAFETY: initial frames come exclusively from install. Resumed
        // frames were captured by this root's syscall/timer trampoline.
        let code = unsafe { syscall::enter_ring3(frame.rip, frame.rsp) };
        ACTIVE.store(false, Ordering::Relaxed);
        *state = PROCESS.lock().take()?;
        if let Some(status) = state.exit {
            REPORTED_EXIT.store(i64::from(status), Ordering::Relaxed);
        }
        self.process = Some(state);
        Some(code)
    }
}
