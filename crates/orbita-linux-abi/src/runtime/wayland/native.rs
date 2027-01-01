//! Run a Linux desktop process in short slices on its own user root.
//! All state remains in the scheduler. A frame crosses into Orbita UI as
//! checked BGRA rows, never as a reference into a live guest mapping.
#[cfg(all(feature = "source-desktop-disk", not(any(feature = "tools", target_os = "orbita"))))]
mod online;
#[cfg(all(feature = "source-desktop-disk", not(any(feature = "tools", target_os = "orbita"))))]
pub use online::SourceTcp;
#[cfg(all(feature = "source-tcp-reuse", not(any(feature = "tools", target_os = "orbita"))))]
use crate::store::desktop::file::reuse::Startup;
mod parked;
#[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
mod reopen;
#[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
pub use reopen::{ReadBlocks, RecentProgram};
#[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
mod startup;
pub use parked::{ParkedDesktop, WindowFailure};

use super::{
    Machine, WindowFrame,
    geometry::{Constraints, Size, Visibility},
    pointer::Input,
    preview::PreviewClose,
};
use crate::{
    context::Registers,
    prelude::*,
    runtime::{Root, environment, notifications},
    store::Store,
    time::{Duration, Instant},
};
use alloc::rc::Rc;
use orbita_abi::window::{CanvasInput, Command, FrameInput, WindowAction};

/// Result of a bounded scheduling slice. All dimensions use source pixels.
#[derive(Default)]
pub struct Step {
    /// Latest committed pixels. The surface identity stays in the process.
    pub frame: Option<WindowFrame>,
    /// One-use read-only bytes. Only a confirmed first network frame can offer them.
    #[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
    pub read_blocks: Option<ReadBlocks>,
    /// Updated window constraints if the active surface changed them.
    pub commands: Vec<Command>,
    /// One authenticated request from the currently displayed surface.
    pub action: Option<WindowAction>,
    /// Exit status, including a normal dismissal of the preview.
    pub exit: Option<i32>,
    /// Number of pointer releases delivered during this slice.
    pub releases: usize,
    /// Number of complete keyboard strokes delivered to the visible surface.
    pub keys: usize,
    /// A complete scan found all threads waiting for an event or deadline.
    /// Exhausting the slice alone never requests an idle delay.
    pub parked: bool,
}

/// Cumulative counts for diagnostics. No user text or input is retained.
#[derive(Clone, Copy, Default)]
pub struct Statistics {
    /// Aggregate IP requests, including failures before reaching the stack.
    pub ip: crate::kernel::tcp::Calls,
    /// SYSCALL stops serviced in the kernel.
    pub syscalls: u64,
    /// Subset of calls completed without a full stop in the scheduler.
    pub local: u64,
    /// Child groups terminated by a confirmed ring-3 CPU fault.
    pub child_faults: u64,
    /// Timer stops.
    pub timers: u64,
    /// Calls that returned ENOSYS.
    pub unsupported: u64,
    /// First sixteen distinct unsupported syscall numbers with totals.
    /// Slots with no calls are represented by a zero count.
    pub missing: [(u16, u64); 16],
    /// Notifications accepted by the owning job.
    pub notifications: u32,
    /// Connections to the private display.
    pub clients: u64,
    /// Additional leader timer turns during startup, at most 512 per display.
    pub leader_turns: u16,
    /// Completed worker handoffs at full local batches before initial configure.
    pub batch_handoffs: u16,
    /// Subset of leader turns granted after a handoff from the sole ready
    /// worker. Present only when the single-CPU experiment is active.
    pub batch_turns: Option<u16>,
    /// Non-empty shared-memory buffers committed by clients.
    pub commits: u64,
    /// Successful snapshots read from another process in this family.
    pub peer_commits: u64,
    /// Total bytes of committed shared-memory buffers, including padding.
    pub bytes: u64,
    /// Bytes read from client mappings for all successful snapshots.
    pub copied_bytes: u64,
    /// Snapshots that reused pixels from the last accepted window frame.
    pub partial_commits: u64,
    /// Commits replacing a frame before the application owner consumed it.
    pub replaced: u64,
    /// Commits that recycled storage instead of allocating a larger buffer.
    pub reused: u64,
    /// Rejected Wayland messages.
    pub protocol_errors: u64,
    /// Closed interface, method and reason classes for the first rejected client.
    #[cfg(feature = "source-child-proof")]
    pub first_rejection: Option<[u8; 3]>,
    /// Latest protocol diagnostic, drawn from static reason strings.
    pub last_error: Option<&'static str>,
}

/// A private Wayland application. The owning kernel job serializes
/// entry, input and destruction with its page tables bound on the same CPU.
pub struct Desktop<'a> {
    machine: Machine<'a>,
    regs: Registers,
    #[cfg(all(feature = "source-tcp-reuse", not(any(feature = "tools", target_os = "orbita"))))]
    startup: Option<(alloc::sync::Arc<Startup>, Instant)>,
    shown: Option<Rc<(u32, u32)>>,
    visibility: Visibility,
    closing: Option<Instant>,
    preview: Option<PreviewClose>,
    resizing: Option<Size>,
    applied: Option<Constraints>,
    done: Option<i32>,
}

// libxkbcommon checks this directory when it creates a context, before
// receiving the complete XKB text from wl_keyboard. A command has a fresh
// private root, with no external include files or access to the host.
fn command_environment(fs: &mut Store) -> Vec<String> {
    fs.mkdir_all("/usr/share/X11/xkb");
    let mut env = environment(fs);
    env.push("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu".into());
    env
}

impl Desktop<'static> {
    /// Unbacked pages in live worker stacks at the current stopped entry.
    #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
    pub fn pending_worker_pages(&self) -> u64 {
        self.machine.vm.pending_worker_pages()
    }

    /// Physical and deferred page counts for the protected initial stack.
    /// Read the actual mappings while the new process is still stopped.
    #[cfg(all(feature = "stack-profile", not(any(feature = "tools", target_os = "orbita"))))]
    pub fn initial_stack_pages(&self) -> Option<(u64, u64)> {
        if self.done.is_some() || self.machine.metrics.as_ref()?.calls != 0 {
            return None;
        }
        self.machine.vm.initial_stack_pages(self.regs.rsp)
    }

    /// Counters for this isolated v5 command and its children, if enabled.
    #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
    pub fn command_pages(&self) -> Option<crate::image::command::PageCounters> {
        self.machine.fs.command_pages.as_ref().map(|m| m.get())
    }

    /// Open an offline v5 program in its own Wayland display. The display
    /// uses Orbita decorations. Arguments cannot add environment variables,
    /// grant network access or enable the Telegram preview protocol.
    pub fn open_command(
        program: &crate::image::command::WindowProgram,
        arguments: &[String],
    ) -> Result<Self, String> {
        Self::command(program, arguments, None)
    }

    /// Start an admitted, unconverted client on a fresh offline display.
    /// No live volume, SDK endpoint or network grant enters this process.
    #[cfg(all(feature = "source-window", not(target_os = "orbita")))]
    pub fn open_source(
        program: crate::runtime::console::linked::SourceWindow, arguments: &[String],
    ) -> Result<Self, String> {
        Self::source(program, arguments, None)
    }

    /// Prepare a command in the supplied private tree. `preview` reserves
    /// close-button handling for the read-only Telegram bundle.
    pub fn open(mut root: Store, args: &[String], preview: bool) -> Result<Self, String> {
        let env = environment(&mut root);
        let machine = Machine::with_root(Root::Owned(Box::new(root)), false);
        Self::prepare(machine, args, preview, env, true)
    }

    /// Prepare a command with an explicit outbound TCP service. The service
    /// validates every destination. No datagrams, listeners or SDK socket
    /// identifiers are made available through this entry point.
    pub fn open_with_tcp(
        mut root: Store,
        args: &[String],
        preview: bool,
        dial: crate::kernel::tcp::Connect,
    ) -> Result<Self, String> {
        let env = environment(&mut root);
        let mut machine = Machine::with_root(Root::Owned(Box::new(root)), false);
        machine.dial = Some(dial);
        machine.ip = crate::runtime::ip::Policy::Client;
        Self::prepare(machine, args, preview, env, true)
    }
}

impl<'a> Desktop<'a> {
    /// Keep the library tree private while binding only the selected home.
    /// Bind before loading the program so initial cwd and HOME agree.
    #[cfg(all(feature = "source-window", not(target_os = "orbita")))]
    fn source(
        program: crate::runtime::console::linked::SourceWindow,
        arguments: &[String],
        home: Option<orbita_fs::DesktopFiles<'a>>,
    ) -> Result<Self, String> {
        let (mut fs, path, main) = program.into_parts()?;
        let args = crate::runtime::console::argv(path, arguments)?;
        let mut env = command_environment(&mut fs);
        let mut machine = Machine::with_root(Root::Owned(Box::new(fs)), false);
        if let Some(home) = home {
            machine.bind_files(home, "/home/user", &mut env);
        }
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if let Some(data) = &machine.fs.resources {
            machine.cwd = data.root().into();
            env.retain(|s| !s.starts_with("PWD="));
            env.push(format!("PWD={}", data.root()));
        }
        crate::runtime::console::Capture::watch_window(&mut machine);
        Self::prepare_with(machine, &args, false, env, false, |machine, args, env| {
            main.enter(machine, args, env)
        })
    }

    fn command(
        program: &crate::image::command::WindowProgram,
        arguments: &[String],
        home: Option<orbita_fs::DesktopFiles<'a>>,
    ) -> Result<Self, String> {
        let (mut fs, path) = Store::from_window(program)?;
        let args = crate::runtime::console::argv(path, arguments)?;
        let mut env = command_environment(&mut fs);
        let mut machine = Machine::with_root(Root::Owned(Box::new(fs)), false);
        if let Some(home) = home {
            machine.bind_files(home, "/home/user", &mut env);
        }
        crate::runtime::console::Capture::watch_window(&mut machine);
        Self::prepare(machine, &args, false, env, false)
    }

    /// Release temporary Telegram block buffers as soon as the compositor
    /// accepts its first client frame, while the direct owner is stopped.
    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    pub fn finish_demand_window(&self) -> bool {
        self.machine.fs.pending.owner.as_ref().is_some_and(|r| r.finish_window())
    }

    /// Borrow an existing private tree for the duration of a command.
    /// No guest mapping survives the end of the session.
    pub fn attach(root: &'a mut Store, args: &[String]) -> Result<Self, String> {
        let env = environment(root);
        Self::prepare(Machine::new(root, false), args, false, env, true)
    }

    fn prepare(
        machine: Machine<'a>, args: &[String], preview: bool, env: Vec<String>, client_frame: bool,
    ) -> Result<Self, String> {
        Self::prepare_with(machine, args, preview, env, client_frame, Machine::load)
    }

    fn prepare_with(
        mut machine: Machine<'a>,
        args: &[String],
        preview: bool,
        mut env: Vec<String>,
        client_frame: bool,
        enter: impl FnOnce(&mut Machine<'a>, &[String], &[String]) -> Result<Registers, String>,
    ) -> Result<Self, String> {
        env.push("QT_WAYLAND_DISABLE_WINDOWDECORATION=1".into());
        machine.start_display(&mut env)?;
        machine.enable_display_keyboard()?;
        let display = machine.display.as_mut().ok_or("missing private display")?;
        display.interactive = true;
        display.client_frame = client_frame;
        display.frame.metrics = Some(Box::default());
        machine.metrics = Some(Box::default());
        machine.notices =
            notifications::Bus::start(&mut machine.domain, &machine.fs, &mut env).map(Box::new);
        if let Some(bus) = &mut machine.notices {
            bus.client_frame = client_frame;
        }
        let regs = enter(&mut machine, args, &env)?;
        let done = machine.exit;
        Ok(Self {
            machine,
            regs,
            #[cfg(all(feature = "source-tcp-reuse", not(any(feature = "tools", target_os = "orbita"))))]
            startup: None,
            shown: None,
            visibility: Visibility::default(),
            closing: None,
            preview: preview.then(PreviewClose::default),
            resizing: None,
            applied: None,
            done,
        })
    }

    fn input(&mut self, event: FrameInput) -> Result<bool, &'static str> {
        if self.closing.is_some() {
            return Ok(false);
        }
        let display = self.machine.display.as_mut().ok_or("display closed")?;
        let (x, y, kind) = match event {
            FrameInput::Idle => return Ok(false),
            FrameInput::Closed => {
                if let Some(owner) = &self.shown
                    && display.close(owner)?
                {
                    self.closing = Some(Instant::now() + Duration::from_millis(900));
                } else {
                    self.done = Some(0);
                }
                return Ok(false);
            }
            FrameInput::Resize {
                width,
                height,
                maximized,
            } => {
                if let Some(preview) = &mut self.preview {
                    preview.cancel();
                }
                self.resizing = Some(Size {
                    width,
                    height,
                    maximized,
                });
                return Ok(false);
            }
            FrameInput::Press { x, y } => (x, y, Input::Press),
            FrameInput::Release { x, y } => (x, y, Input::Release),
            FrameInput::Move { x, y } => (x, y, Input::Move),
        };
        let Some(owner) = &self.shown else {
            return Ok(false);
        };
        let delivered = display.pointer(owner, x, y, kind)?;
        if let Some(preview) = &mut self.preview {
            if !delivered {
                preview.cancel();
            } else if preview.released(owner, x, y, kind) && display.close(owner)? {
                self.closing = Some(Instant::now() + Duration::from_millis(900));
            }
        }
        Ok(delivered && kind == Input::Release)
    }

    /// Deliver a completed click from a device without separate press and
    /// release events. Reject clicks without a current, live surface.
    pub fn click(&mut self, x: u16, y: u16) -> Result<bool, &'static str> {
        if self.done.is_some() || self.closing.is_some() {
            return Ok(false);
        }
        let Some(target) = &self.shown else {
            return Ok(false);
        };
        self.machine
            .display
            .as_mut()
            .ok_or("display closed")?
            .click(target, x, y)
    }

    /// Deliver pending events, then run for at most 16 ms before returning
    /// control to the desktop. Blocked threads return early without sleeping.
    pub fn advance(&mut self, input: &[FrameInput], millis: u32) -> Result<Step, String> {
        self.schedule(input.iter().copied().map(CanvasInput::Frame), millis)
    }

    /// Run one slice with opt-in text, editing commands and frame events.
    /// No character is retained for a future surface or a closing client.
    pub fn advance_canvas(&mut self, input: &[CanvasInput], millis: u32) -> Result<Step, String> {
        self.schedule(input.iter().copied(), millis)
    }

    fn schedule(
        &mut self,
        input: impl Iterator<Item = CanvasInput>,
        millis: u32,
    ) -> Result<Step, String> {
        let mut result = Step::default();
        for event in input {
            if self.done.is_some() {
                break;
            }
            if let CanvasInput::Frame(frame) = event {
                result.releases += usize::from(self.input(frame)?);
            } else if self.closing.is_none()
                && let Some(owner) = &self.shown
            {
                let display = self.machine.display.as_mut().ok_or("display closed")?;
                result.keys += usize::from(display.keyboard(owner, event)?);
            }
        }
        if self.closing.is_some_and(|end| Instant::now() >= end) {
            self.done = Some(0);
        }
        if self.done.is_some() || millis == 0 {
            result.exit = self.done;
            return Ok(result);
        }
        launch_time!(self.machine, Service, self.machine.service_display());
        self.machine.slice_deadline =
            Some(Instant::now() + Duration::from_millis(u64::from(millis.min(16))));
        self.done = self.machine.resume(&mut self.regs)?;
        result.parked = self.machine.waiting_for_events;
        let display = self.machine.display.as_mut().ok_or("display closed")?;
        result.frame = display.take_window(&mut self.shown)?;
        #[cfg(all(feature = "source-tcp-reuse", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some((_, until)) = &self.startup
            && (result.frame.is_some() || self.done.is_some() || Instant::now() >= *until)
        {
            #[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
            if result.frame.is_some() && self.done.is_none()
                && self.machine.dial.is_some() && Instant::now() < *until
                && let Some((data, _)) = self.startup.take()
            {
                result.read_blocks = ReadBlocks::from_verified(data);
            }
            self.startup = None;
        }
        if let Some(owner) = &self.shown {
            if result.frame.is_some() {
                display.focus_keys(owner)?;
            }
            if let Some(update) = display.update(owner, self.resizing)? {
                self.visibility = Visibility::Mapped;
                self.resizing = None;
                if self.applied != Some(update.constraints) {
                    let Constraints {
                        limits: [w, h, a, b],
                        caption: [bar, l, r],
                    } = update.constraints;
                    result.commands.push(Command::Limits(w, h, a, b));
                    result.commands.push(Command::Titlebar(bar, l, r));
                    self.applied = Some(update.constraints);
                }
                result.action = update.command;
            } else if self.visibility.last_window_closed(display, Instant::now()) {
                self.done = Some(0);
            }
        }
        result.exit = self.done;
        Ok(result)
    }

    /// Return a snapshot only after the window accepted its visible rows.
    /// Drop rejected frames so they cannot become a damage reference.
    pub fn recycle(&mut self, frame: WindowFrame) {
        if let Some(display) = &mut self.machine.display {
            display.frame.recycle_window(frame);
        }
    }

    /// Last printable lines from stderr of a generic window. For display
    /// in this desktop session only, never on a serial or system-wide log.
    pub fn diagnostic(&self) -> Vec<String> {
        self.machine
            .capture
            .as_ref()
            .map(|c| c.diagnostic())
            .unwrap_or_default()
    }

    /// Distinct data files opened and consumed, successful opens, bytes
    /// supplied to reads and to maps. No account of metadata/header probes.
    #[cfg(feature = "source-outcome")]
    pub fn resource_counts(&self) -> [u64; 5] {
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if let Some(data) = &self.machine.fs.resources {
            return data.counts();
        }
        [0; 5]
    }

    /// Complete and partial read-only mapping inputs for this source family.
    /// Counts successful delivery of bytes, not subsequent VM installation.
    #[cfg(all(feature = "source-resource-stats", not(target_os = "orbita")))]
    pub fn resource_stats(&self) -> Option<impl core::fmt::Display> {
        Some(self.machine.fs.resources.as_ref()?.stats())
    }

    /// One-shot result of the first real widget payload request. A valid
    /// directory alone does not prove that the browser called library code.
    #[cfg(all(feature = "source-widget", feature = "source-child-proof", not(target_os = "orbita")))]
    pub fn take_widget_result(&self) -> Option<bool> {
        self.machine.fs.resources.as_ref()?.take_widget_result()
    }

    /// Final private-library mapping masks for the main process, then children.
    /// Each row summarizes successes, refused modes and broad error classes.
    /// Even an installed executable mapping is not proof of execution.
    #[cfg(all(feature = "source-widget", feature = "source-child-proof", not(target_os = "orbita")))]
    pub fn widget_maps(&self) -> Option<[[u8; 3]; 2]> {
        self.machine.fs.resources.as_ref()?.widget_maps()
    }

    /// Successful read and pread categories for the verified private module.
    /// The first row covers the main process and the second covers its children.
    #[cfg(all(feature = "source-widget", feature = "source-child-proof", not(target_os = "orbita")))]
    pub fn widget_reads(&self) -> Option<[[u8; 2]; 2]> {
        self.machine.fs.resources.as_ref()?.widget_reads()
    }

    /// Numeric wait classes and bounded primary dispatches between USB turns.
    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    pub fn startup_activity(&self) -> impl core::fmt::Display + '_ {
        startup::sample(&self.machine)
    }

    /// Numeric categories and recent dispatches for a failed USB launch.
    /// The returned view borrows this stopped process and reads no new user data.
    #[cfg(feature = "source-outcome")]
    pub fn launch_outcome(&self) -> impl core::fmt::Display + '_ {
        let m = &self.machine;
        m.tail.outcome(m.family.current_lookups())
    }

    /// Primary exit syscall and last child status actually consumed by wait.
    /// Excludes peeks, failed copies, task ids, guest pointers and file names.
    #[cfg(feature = "source-outcome")]
    pub fn wait_outcome(&self) -> impl core::fmt::Display + '_ {
        self.machine.family.wait_outcome()
    }

    /// Totals and the first 32 process exits, including non-waitable children.
    /// Excludes the primary process and never consumes any wait status.
    #[cfg(feature = "source-child-proof")]
    pub fn child_exits(&self) -> (u32, u32, impl ExactSizeIterator<Item = impl core::fmt::Display + '_> + '_) {
        self.machine.family.child_proof.snapshot()
    }

    /// First confirmed child fault for the presented desktop owner's profile.
    #[cfg(feature = "source-child-proof")]
    pub fn presented_child(&self) -> Option<impl core::fmt::Display + '_> {
        self.machine.tail.presented_child()
    }

    /// Numeric history of the same first stopped group as launch_outcome().
    #[cfg(feature = "source-outcome")]
    pub fn child_outcome(&self) -> Option<impl core::fmt::Display + '_> {
        self.machine.tail.child_outcome()
    }

    /// Bounded activity of the first two faulted children, including their
    /// file classes. Only with `syscall-tail`. No identifiers or arguments.
    pub fn child_lookups(&self) -> Option<impl core::fmt::Display + '_> {
        #[cfg(feature = "syscall-tail")]
        return self.machine.tail.child_report();
        #[cfg(not(feature = "syscall-tail"))]
        None::<&str>
    }

    /// Saved task states at a scheduler boundary. No event polling, user
    /// memory reads, task names, addresses, descriptors or IDs.
    pub fn task_activity(&self) -> Option<String> {
        #[cfg(feature = "syscall-tail")]
        return self.machine.task_activity();
        #[cfg(not(feature = "syscall-tail"))]
        None
    }

    /// Release through stream consumption, first same-surface snapshot
    /// and first accepted live ticket. Background animation can qualify.
    #[cfg(feature = "input-profile")]
    pub fn input_response(&self) -> Option<impl core::fmt::Display + '_> {
        self.machine.display.as_ref()?.frame.input.response()
    }

    /// First private pointer gesture and later same-surface snapshots.
    /// Drained means removed from the socket queue, not processed by an
    /// application. No timing, coordinates or surface IDs are recorded.
    pub fn pointer_activity(&self) -> Option<impl core::fmt::Display + '_> {
        #[cfg(feature = "syscall-tail")]
        return self.machine.display.as_ref()?.frame.input.report();
        #[cfg(not(feature = "syscall-tail"))]
        None::<&str>
    }

    /// Family-wide breakpoint deliveries, successful returns and refusals.
    /// No handler addresses or application-supplied text are exported.
    pub fn breakpoint_activity(&self) -> Option<impl core::fmt::Display + '_> {
        #[cfg(feature = "syscall-tail")]
        return Some(&self.machine.metrics.as_deref()?.breakpoints);
        #[cfg(not(feature = "syscall-tail"))]
        None::<&str>
    }

    /// Group history at the first breakpoint and the number of successful
    /// same-thread SIGTRAP posts in the family after that observation.
    pub fn breakpoint_origin(&self) -> Option<(&str, u64)> {
        #[cfg(feature = "syscall-tail")]
        {
            let stats = &self.machine.metrics.as_deref()?.breakpoints;
            return (!stats.origin.is_empty()).then_some((&stats.origin, stats.queued_self));
        }
        #[cfg(not(feature = "syscall-tail"))]
        None
    }

    /// Confirmed permission transitions, denials and unsupported Landlock
    /// operations. No user text, pointers, object names or process IDs.
    pub fn policy_activity(&self) -> Option<impl core::fmt::Display + '_> {
        #[cfg(feature = "syscall-tail")]
        return self.machine.tail.policy.report();
        #[cfg(not(feature = "syscall-tail"))]
        None::<&str>
    }

    /// Successful self-execs and hardware-fault publications of this
    /// selected main only. Counts exclude tools, mapped files and copyin.
    #[cfg(all(feature = "source-reuse-stats", not(any(feature = "tools", target_os = "orbita"))))]
    pub fn reuse_stats(&self) -> Option<impl core::fmt::Display + '_> {
        self.machine.fs.pending.selected.as_ref()?;
        Some(&self.machine.reuse)
    }

    /// Take one aggregate of authenticated system reads for this family.
    /// The optional probe retains no file content, names or page numbers.
    #[cfg(all(feature = "source-index-reads", not(any(feature = "tools", target_os = "orbita"))))]
    pub fn finish_index_reads(&self) -> Option<impl core::fmt::Display> {
        self.machine.fs.pending.system.as_ref()?.index_reads()
    }

    /// Enable aggregate syscall-number counts on scheduler stops. No
    /// timestamps, arguments, memory addresses or input values are recorded.
    pub fn count_scheduled_calls(&mut self) {
        if let Some(m) = &mut self.machine.metrics {
            m.count_scheduled();
        }
    }

    /// Begin timing a newly mapped application with a calibrated microsecond
    /// clock. This also enables the independent scheduler stop histogram.
    #[cfg(feature = "launch-profile")]
    pub fn profile_launch(&mut self, now_us: fn() -> u64) {
        self.count_scheduled_calls();
        self.machine.launch.begin(now_us);
        #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
        if let Some(probe) = self.machine.vm.group_probe() { probe.begin(); }
    }

    /// Stop measuring at the first accepted surface. Subsequent application
    /// turns keep counting calls but neither read the clock nor sample PCs.
    #[cfg(feature = "launch-profile")]
    pub fn finish_launch_profile(&mut self) -> Option<crate::runtime::LaunchProfile> {
        let report = self.machine.launch.finish();
        #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
        let report = report.map(|mut row| {
            row.groups = self.machine.vm.group_probe().and_then(|probe| probe.finish());
            row
        });
        report
    }

    /// The eight most frequent numbered stops. Ties use ascending syscall
    /// number. Zero counts are unused slots. Local replies do not stop.
    pub fn scheduled_calls(&self) -> [(u16, u64); 8] {
        self.machine
            .metrics
            .as_ref()
            .map_or([(0, 0); 8], |m| m.busiest())
    }

    /// Is the displayed surface still live, and has its client requested a
    /// keyboard? A subsequent authenticated turn determines actual delivery.
    #[cfg(feature = "source-key-proof")]
    pub fn keyboard_target(&self) -> (bool, bool) {
        match (&self.machine.display, &self.shown) {
            (Some(display), Some(owner)) => display.keyboard_target(owner),
            _ => (false, false),
        }
    }

    /// Snapshot of call and protocol totals for the kernel test log.
    pub fn statistics(&self) -> Statistics {
        let mut result = Statistics {
            notifications: self
                .machine
                .notices
                .as_ref()
                .map_or(0, |bus| bus.accepted()),
            ..Statistics::default()
        };
        if let Some(m) = &self.machine.metrics {
            result.ip = m.ip;
            result.syscalls = m.calls;
            result.local = m.local;
            result.child_faults = m.child_faults;
            result.timers = m.timers;
            result.unsupported = m.unsupported;
            result.missing = m.missing;
        }
        if let Some(display) = &self.machine.display {
            (result.copied_bytes, result.partial_commits) = display.frame.copy_totals();
        }
        if let Some(m) = self
            .machine
            .display
            .as_ref()
            .and_then(|d| d.frame.metrics.as_ref())
        {
            result.clients = m.connected;
            result.leader_turns = m.leader_turns;
            result.batch_handoffs = m.batch_handoffs;
            #[cfg(feature = "batch-turn")]
            if crate::runtime::tasks::BATCH_TURN {
                result.batch_turns = Some(m.batch_turns);
            }
            result.commits = m.commits;
            result.peer_commits = m.peer_commits;
            result.bytes = m.bytes;
            result.replaced = m.replaced;
            result.reused = m.reused;
            result.protocol_errors = m.errors;
            result.last_error = m.last;
            #[cfg(feature = "source-child-proof")]
            {
                result.first_rejection = m.rejection;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "stack-profile", feature = "command-pages",
              not(any(feature = "tools", target_os = "orbita", feature = "parallel-quantum"))))]
    #[test]
    #[ignore = "requires the pinned ORBITA_TELEGRAM_READY volume"]
    fn ordinary_telegram_reader_enters_with_measured_stack() {
        use crate::profile::{COMMAND, Telegram};
        let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
        let mut profile = Telegram::new(alloc::sync::Arc::new(std::fs::read(path).unwrap())).unwrap();
        assert!(profile.mount().is_err());
        while !profile.check_block().unwrap() {}
        let fs = profile.mount().unwrap();
        assert_eq!(Telegram::inventory(&fs), Ok((4, 384)));
        let app = Desktop::open(fs, &[COMMAND.into()], true).unwrap();
        assert!(app.command_pages().is_none());
        assert!(!app.machine.vm.has_primary());
        let expected = if cfg!(feature = "demand-stack") { (16, 2032) } else { (2048, 0) };
        assert_eq!(app.initial_stack_pages(), Some(expected));
    }

    #[test]
    fn a_graphical_command_has_its_own_xkb_search_root_but_no_external_layout_files() {
        let mut root = Store::new();
        let other = Store::new();
        let dir = "/usr/share/X11/xkb";
        let env = command_environment(&mut root);
        assert!(root.dirs.contains(dir));
        assert!(root.dirs.contains("/usr/share/X11"));
        assert!(!other.dirs.contains(dir));
        assert!(
            !root
                .files
                .keys()
                .chain(root.links.keys())
                .any(|p| p.starts_with(dir))
        );
        assert!(
            env.iter()
                .any(|e| e == "LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu")
        );
    }

    #[test]
    fn no_raw_process_entry_or_network_on_an_invalid_bundle() {
        let fs = Store::new();
        assert!(Desktop::open(fs, &["/missing".into()], false).is_err());
        let mut fs = Store::new();
        fs.insert("/run/user/1000/wayland-0", Vec::new());
        assert_eq!(
            Desktop::open(fs, &["/bin/true".into()], false)
                .err()
                .as_deref(),
            Some("Wayland socket in use")
        );
    }

    #[test]
    fn native_wait_rechecks_on_each_turn_and_close_bypasses_the_idle_delay() {
        let mut root = Store::new();
        let mut machine = Machine::new(&mut root, false);
        assert!(!machine.scheduler_parked && !machine.waiting_for_events);
        machine.start_display(&mut Vec::new()).unwrap();
        let mut regs = Registers::default();
        machine.wait_signal(1 << 9, 0, None);
        machine.slice_deadline = Some(Instant::now());
        machine.rotate(&mut regs, false).unwrap();
        assert!(machine.scheduler_parked && !machine.waiting_for_events);
        let mut desktop = Desktop {
            machine,
            regs,
            #[cfg(all(feature = "source-tcp-reuse", not(any(feature = "tools", target_os = "orbita"))))]
            startup: None,
            shown: None,
            visibility: Visibility::default(),
            closing: None,
            preview: None,
            resizing: None,
            applied: None,
            done: None,
        };
        assert!(desktop.advance(&[], 16).unwrap().parked);
        assert!(!desktop.advance(&[], 0).unwrap().parked);
        let stop = desktop.advance(&[FrameInput::Closed], 16).unwrap();
        assert_eq!(stop.exit, Some(0));
        assert!(!stop.parked);
        drop(desktop);
        let next = Machine::new(&mut root, false);
        assert!(!next.scheduler_parked && !next.waiting_for_events);
    }

    #[cfg(feature = "launch-profile")]
    #[test]
    fn launch_profile_stops_reading_the_clock_but_keeps_counting_calls() {
        use core::sync::atomic::{AtomicU64, Ordering};
        static CLOCK: AtomicU64 = AtomicU64::new(0);
        let mut d = Desktop::open(Store::new(), &["/bin/true".into()], false).unwrap();
        assert!(d.finish_launch_profile().is_none());
        d.profile_launch(|| CLOCK.fetch_add(7, Ordering::Relaxed));
        d.machine.metrics.as_mut().unwrap().trap(202);
        launch_time!(d.machine, Service, d.machine.service_display());
        let first = d.finish_launch_profile().unwrap();
        assert_eq!((first.service, first.dispatch, first.enter), (7, 0, 0));
        assert_eq!(d.scheduled_calls()[0], (202, 1));
        d.machine.metrics.as_mut().unwrap().trap(202);
        launch_time!(d.machine, Service, d.machine.service_display());
        assert_eq!(CLOCK.load(Ordering::Relaxed), 14);
        assert!(d.finish_launch_profile().is_none());
        assert_eq!(d.scheduled_calls()[0], (202, 2));
    }

    #[test]
    fn an_exited_native_command_cannot_resume_again_from_a_ui_event() {
        let mut desktop = Desktop::open(Store::new(), &["/bin/true".into()], true).unwrap();
        let event = FrameInput::Release { x: 1, y: 1 };
        for time in [0, 10, u32::MAX] {
            let step = desktop.advance(&[event], time).unwrap();
            assert!(step.frame.is_none());
            assert_eq!(step.exit, Some(0));
            assert_eq!(step.releases, 0);
        }
        assert_eq!(desktop.statistics().syscalls, 0);
    }
}
