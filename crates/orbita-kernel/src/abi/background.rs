//! Independent desktop process families. User instructions run on APs with
//! private roots. Workers read pinned versions and prepare bounded writes.
//! The BSP owns metadata, publication, process trees and window events.
use super::*;
#[cfg(feature = "test-kit")]
use crate::gui::between::Admission;
use alloc::{boxed::Box, collections::VecDeque};
use alloc::sync::Arc;
use orbita_ui::gfx::bitmap::BitmapWallpaper;
use orbita_abi::window::{Command as WindowCommand, FrameInput as PointerInput};
mod service;
mod sdk_image;
pub(crate) mod linux_window;
#[cfg(feature = "v8-runtime")]
pub(crate) mod script;
use orbita_arch_x86_64::{ap_user, smp_ap, syscall, user_timer};
use orbita_mm::paging::{DirectRoot, UserSpaceLayout};
use orbita_ui::{
    apps::{App, native::NativeView},
    shell::{Desktop, native_notices::{Outbox, Channel}},
    view_updates::{Labels, Mailbox, PATCH_LIMIT, WindowIcon},
};

const MAX_JOBS: usize = 16;

// As with V8, the package transport is the boot-time trust boundary. Keep
// its immutable version alive; mutable app paths and names are insufficient.
static PAINT: spin::Once<orbita_process::OrbExec> = spin::Once::new();

pub(crate) fn pin_paint(raw: &Arc<Vec<u8>>) {
    if let Ok(factory) = orbita_process::OrbExec::parse_version(raw)
        && factory.name() == "paint" && !factory.requires_root() && !factory.payload().is_empty()
    {
        PAINT.call_once(|| factory);
    }
}

fn factory_paint(name: &str, payload: &[u8]) -> bool {
    name == "paint" && PAINT.get().is_some_and(|factory| {
        let expected = factory.payload();
        // The menu normally retains the exact allocation. The shell can
        // supply a private copy of the same executable.
        core::ptr::eq(expected, payload) || expected == payload
    })
}

static JOBS: Mutex<VecDeque<Box<Job>>> = Mutex::new(VecDeque::new());
static RESULT: Mutex<Option<String>> = Mutex::new(None);
static BRIDGE: Mutex<Option<Box<Bridge>>> = Mutex::new(None);

// Type and ownership survive a yield, cancellation and linux.take().
// SDK roots can fork or replace their APP leaves. A direct job only maps
// user data above the supervisor-only identity window.
enum JobTables {
    Sdk(CloneFrames),
    Direct(DirectRoot),
}

impl JobTables {
    // All callers have either never activated the job or switched to
    // kernel CR3 and detached the high tables in scheduler::end_root.
    fn release(self) {
        match self {
            Self::Sdk(tables) => tables.release(),
            Self::Direct(root) => root.release(),
        }
    }
}

struct Job {
    name: String,
    root: u64,
    linux: Option<linux_window::Session>,
    #[cfg(feature = "v8-runtime")]
    resident: Option<foreign::Resident>,
    tables: JobTables,
    entry: u64,
    slices: u64,
    worker: Option<usize>,
    port: Option<Box<service::Port>>,
    preemptions: u64,
    last: Option<ap_user::Interval>,
    local: bool,
    family: Option<crate::scheduler::Scheduler>,
    resume: Option<syscall::ResumeFrame>,
    timer: Option<user_timer::Registration>,
    startup: Option<Startup>,
    files: ProcessFiles,
    net: String,
    output: Vec<String>,
    child_output: Option<(Vec<u8>, Vec<u8>)>,
    input: ConsoleInput,
    exit: i64,
    bridge: Option<Box<Bridge>>,
}

#[derive(Default)]
struct Bridge {
    owner: u32,
    #[cfg(feature = "v8-runtime")]
    script: Option<script::Worker>,
    #[cfg(feature = "v8-runtime")]
    client: script::client::Client,
    #[cfg(feature = "v8-runtime")]
    command: bool,
    started: u64,
    reserved: Option<u64>,
    window: Option<u64>,
    view: Option<NativeView>,
    media: bool,
    frame: Option<Arc<BitmapWallpaper>>,
    icon: Option<WindowIcon>,
    icon_set: bool,
    interactive_frame: bool,
    extended_input: bool,
    factory_paint: bool,
    window_commands: VecDeque<WindowCommand>,
    workspace_name: Option<&'static str>,
    argument: Option<String>,
    workspace: bool,
    exchange: orbita_ui::view_updates::Exchange,
    labels: Labels,
    inbox: Mailbox,
    parked: Option<syscall::ResumeFrame>,
    clicked: bool,
    preference: Option<String>,
    open: Option<orbita_ui::shell::ViewOpen>,
    copy: Option<String>,
    notifications: Outbox,
    telegram_tcp: Option<linux_window::network::Grant>,
}

/// Account changes run between scheduler slices. Keep the old file
/// namespace pinned until all workers and their view handles are gone.
pub(crate) fn account_switch_allowed() -> bool {
    let Some(jobs) = JOBS.try_lock() else { return false };
    jobs.is_empty() && BRIDGE.try_lock().is_some_and(|b| b.is_none())
}

pub(crate) fn clear_job_result() {
    RESULT.lock().take();
}

pub(crate) fn job_status() -> String {
    let jobs = JOBS.lock();
    if jobs.is_empty() {
        return RESULT
            .lock()
            .clone()
            .unwrap_or_else(|| String::from("idle"));
    }
    jobs.iter()
        .map(|job| {
            let b = job.bridge.as_ref().unwrap();
            let state = if b.parked.is_some() {
                "waiting"
            } else {
                "running"
            };
            let cpu = if job.local {
                String::from("bsp")
            } else if let Some(worker) = job.worker {
                format!("ap{}", worker + 1)
            } else if let Some(last) = job.last {
                format!("apic{}", last.cpu)
            } else {
                String::from("ready")
            };
            format!("{} {state} ({}) pid={} cpu={cpu}", job.name, job.slices, b.owner)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn start_background(
    name: &str,
    net: String,
    payload: &[u8],
    startup: Startup,
    reserved: Option<u64>,
) -> Result<u32, String> {
    launch(name, net, payload, startup, reserved, None,
        #[cfg(feature = "v8-runtime")]
        None,
    )
}

fn launch(
    name: &str,
    net: String,
    payload: &[u8],
    startup: Startup,
    reserved: Option<u64>,
    linux: Option<linux_window::Session>,
    #[cfg(feature = "v8-runtime")] worker: Option<script::Worker>,
) -> Result<u32, String> {
    let _reservation = NATIVE_EXECUTIONS
        .begin()
        .map_err(|_| String::from("bg: native execution busy"))?;
    let pid = startup.pid;
    let job = prepare(name, net, payload, startup, reserved, linux,
        #[cfg(feature = "v8-runtime")]
        worker,
    )?;
    #[cfg(feature = "desktop-usb-profile")]
    let mut job = job;
    #[cfg(feature = "desktop-usb-profile")]
    if let Some(session) = job.linux.as_mut() { session.profile_queued(pid); }
    JOBS.lock().push_back(job);
    Ok(pid)
}

// A private foreground client holds its own reservation. Neither it nor a
// background job can construct a new root while a user frame is active.
fn prepare(
    name: &str,
    net: String,
    payload: &[u8],
    startup: Startup,
    reserved: Option<u64>,
    linux: Option<linux_window::Session>,
    #[cfg(feature = "v8-runtime")] worker: Option<script::Worker>,
) -> Result<Box<Job>, String> {
    // Only a reserved, kernel-selected Telegram session uses the launcher
    // format. A matching package name or a shell launch is insufficient.
    let launcher = reserved.is_some() && linux.as_ref().is_some_and(|s| s.channel() == Channel::Telegram);
    #[cfg(feature = "test-kit")]
    if launcher { Admission::Root.begin(); }
    let started = monotonic_ms();
    let source = crate::paging_setup::current_user_pml4().ok_or("bg: ring 3 unavailable")?;
    if !user_timer::available() {
        return Err(String::from("bg: LAPIC unavailable"));
    }
    if JOBS.lock().len() >= MAX_JOBS {
        return Err(String::from("bg: desktop job limit reached"));
    }
    let layout = UserSpaceLayout {
        base: crate::paging_setup::APP_REGION_BASE,
        size: crate::paging_setup::APP_REGION_SIZE as u64,
    };
    let reservation = layout.size / orbita_mm::PAGE_SIZE as u64;
    #[cfg(feature = "v8-runtime")]
    let resident = match worker.as_ref() {
        Some(w) => Some(w.resident(&startup).ok_or("bg: invalid native worker")?),
        None => None,
    };
    #[cfg(feature = "v8-runtime")]
    let direct_entry = resident.as_ref().map(|r| r.entry());
    #[cfg(not(feature = "v8-runtime"))]
    let direct_entry: Option<u64> = None;
    // A profile has no user-mode loader to install. The actual entry is
    // selected after the complete volume and program mappings are checked.
    let direct_entry = direct_entry.or_else(|| linux.as_ref().map(|_| orbita_abi::context::MAP_BASE));
    // Both the V8 worker and a private desktop app install their own
    // mappings. Give them private tables, but no SDK data pages.
    let pages = if direct_entry.is_some() { 0 } else { reservation };
    let sdk_tables = 3 + reservation.div_ceil(512);
    let needed = if direct_entry.is_some() {
        DirectRoot::TABLE_COUNT as u64
    } else {
        pages + sdk_tables
    };
    if crate::scheduler::available_frames() < needed {
        return Err(String::from("bg: insufficient physical memory"));
    }
    // Validate the entire reserved APP window before publication. Its only
    // later owner is this job. No user mapping can edit these low entries.
    let (root, entry, tables) = if let Some(entry) = direct_entry {
        let memory = CloneFrames::new();
        let direct = DirectRoot::new(&memory, source, layout)
            .ok_or("bg: direct address space allocation failed")?;
        if direct.layout() != layout || !direct.validate(&memory) {
            direct.release();
            return Err(String::from("bg: invalid direct address space"));
        }
        (direct.address(), entry, JobTables::Direct(direct))
    } else {
        let image = checked_image(payload)
            .map_err(|e| format!("bg: invalid native image ({e:?})"))?;
        let mut tables = CloneFrames::new();
        tables.frames.try_reserve_exact(sdk_tables as usize).map_err(|_| "bg: allocation failed")?;
        let Some(root) = sdk_image::map(&mut tables, source, layout, image) else {
            // The image mapper has already returned every unpublished leaf.
            tables.release();
            return Err(String::from("bg: address space allocation failed"));
        };
        (root, image.entry(), JobTables::Sdk(tables))
    };
    #[cfg(feature = "test-kit")]
    if launcher { Admission::Job.begin(); }
    let pid = startup.pid;
    // Only the kernel-selected, pinned session can display Telegram's badge.
    // In particular no SDK package name, path or argv can claim a profile.
    let channel = linux.as_ref().map_or(Channel::Orbita, linux_window::Session::channel);
    let workspace_name = ["terminal", "editor", "explorer", "preferences", "browser"].into_iter().find(|s| *s == name);
    let argument = startup.arguments.split(|b| *b == 0).nth(1)
        .filter(|s| !s.is_empty()).and_then(|s| core::str::from_utf8(s).ok()).map(String::from);
    let local = linux.is_some() || smp_ap::online_workers() == 0;
    #[cfg(feature = "v8-runtime")]
    let local = local || name == "browser" || worker.is_some();
    // A BSP-only job never migrates to an AP. Only the AP dispatcher needs
    // a separate copy of the launch packet and its own file and view state.
    let port = (!local).then(|| {
        // SAFETY: the AP owns its private port until collection.
        unsafe { ap_user::install_service(service::dispatch) };
        Box::new(service::Port::new(&startup))
    });
    let paint = linux.is_none() && direct_entry.is_none() && factory_paint(name, payload);
    let job = Box::new(Job {
        name: name.into(),
        root,
        #[cfg(feature = "v8-runtime")]
        resident,
        tables,
        entry,
        slices: 0,
        worker: None,
        port,
        preemptions: 0,
        last: None,
        local,
        family: None,
        linux,
        startup: Some(startup),
        files: ProcessFiles::new(),
        net,
        output: Vec::new(),
        child_output: None,
        input: ConsoleInput::new(),
        exit: NO_EXIT,
        timer: None,
        resume: None,
        bridge: Some(Box::new(Bridge {
            owner: pid,
            factory_paint: paint,
            #[cfg(feature = "v8-runtime")]
            script: worker,
            started,
            reserved,
            workspace_name,
            argument,
            notifications: Outbox::new(channel),
            ..Default::default()
        })),
    });
    #[cfg(feature = "test-kit")]
    if launcher { Admission::LoadLog.begin(); }
    let mapping_ms = monotonic_ms().saturating_sub(started);
    if launcher {
        let record = crate::gui::telegram_log::Record::Load { pid, mapping_ms, sdk_pages: pages };
        orbita_platform::log_record_fmt(format_args!("{record}"));
    } else {
        orbita_platform::log_record_fmt(format_args!(
            "desktop: load {name} pid={pid} mapping+image={mapping_ms}ms sdk_pages={pages}"
        ));
    }
    #[cfg(feature = "test-kit")]
    if launcher { Admission::Publish.begin(); }
    Ok(job)
}

impl Job {
    fn ready(&self, now: u64) -> bool {
        let b = self.bridge.as_ref().unwrap();
        if let Some(linux) = &self.linux {
            return b.inbox.ready(now) || linux.ready(now);
        }
        #[cfg(feature = "v8-runtime")]
        if let Some(engine) = &b.script {
            return b.parked.is_none() || engine.ready(now);
        }
        #[cfg(feature = "v8-runtime")]
        if b.client.waiting() {
            return script::client::readable(&b.client, now);
        }
        b.parked.is_none() || b.inbox.ready(now)
    }

    fn exchange_abi(&mut self) {
        use core::mem::swap;
        swap(&mut self.startup, &mut *STARTUP.lock());
        swap(&mut self.files, &mut *READ_DESCRIPTORS.lock());
        swap(&mut self.net, &mut *NET_INFO.lock());
        swap(&mut self.output, &mut *STDOUT.lock());
        swap(&mut self.child_output, &mut *CHILD_OUTPUT.lock());
        swap(&mut self.input, &mut *CONSOLE_INPUT.lock());
        swap(&mut self.bridge, &mut *BRIDGE.lock());
        self.exit = REPORTED_EXIT.swap(self.exit, Ordering::Relaxed);
    }

    fn wake(&mut self, now: u64) {
        let b = self.bridge.as_mut().unwrap();
        if let Some(mut frame) = b.parked.take() {
            #[cfg(feature = "v8-runtime")]
            if b.script.is_some() || b.client.wake() {
                frame.rax = orbita_abi::nr::SCRIPT_READY;
                self.resume = Some(frame);
                return;
            }
            frame.rax = b.take_event(now).expect("runnable parked window");
            self.resume = Some(frame);
        }
    }

    fn send(&mut self, slot: usize, now: u64, fs: &MemoryVolume) -> bool {
        if self.linux.is_some() { return false; }
        // Script jobs never enter the AP file or view service. A future
        // change to scheduling policy must not silently enlarge their ABI.
        #[cfg(feature = "v8-runtime")]
        if self.bridge.as_ref().unwrap().script.is_some() { return false; }
        self.wake(now);
        let frame = self.resume.get_or_insert_with(|| {
            ap_user::initial(self.root, self.entry, USER_STACK_TOP)
        });
        let bridge = self.bridge.as_mut().unwrap();
        let pid = bridge.owner;
        let mut port = self.port.take().unwrap();
        port.files.refresh(&self.files, fs);
        port.workspace = bridge.workspace;
        port.accepts_frame = bridge.accepts_frame();
        port.accepts_icon = bridge.accepts_icon();
        port.extended_input = bridge.extended_input;
        port.labels = core::mem::take(&mut bridge.labels);
        service::deliver(slot, port);
        // SAFETY: worker ownership excludes this job from all BSP entry
        // and teardown paths until the matching frame is collected.
        if !unsafe { ap_user::submit(slot, pid, frame) } {
            self.reclaim(slot);
            return false;
        }
        self.worker = Some(slot);
        self.resume = None;
        true
    }

    fn reclaim(&mut self, slot: usize) {
        let mut port = service::reclaim(slot);
        port.files.clear();
        let b = self.bridge.as_mut().unwrap();
        b.labels = core::mem::take(&mut port.labels);
        match port.update.take() {
            Some(service::Update::Mount(view)) if !b.workspace => b.mount(view),
            Some(service::Update::Frame(image)) => { b.stage_frame(image); },
            _ => {}
        }
        if let Some(icon) = port.icon.take() {
            b.stage_icon(icon);
        }
        self.port = Some(port);
    }

    fn run_slice(&mut self, fs: &mut MemoryVolume, now: u64, mut remote: Option<ap_user::Completion>, abort: bool) -> Option<i64> {
        #[cfg(feature = "v8-runtime")]
        let engine = self.bridge.as_ref().unwrap().script.as_ref();
        #[cfg(feature = "v8-runtime")]
        let (restricted, cancelled) = (engine.is_some(), engine.is_some_and(|s| s.closed(now)));
        #[cfg(not(feature = "v8-runtime"))]
        let cancelled = false;
        #[cfg(feature = "test-kit")]
        if let Some(linux) = self.linux.as_mut() { linux.launch.admitted(); }
        self.wake(now);
        debug_assert!(self.worker.is_none());
        self.exchange_abi();
        // A direct desktop command receives a typed, short borrow. Never
        // publish a second route to the volume through the SDK dispatcher.
        if self.linux.is_some() {
            ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        } else {
            ABI_FS.store(fs, Ordering::Relaxed);
        }
        // SAFETY: only this job can access the private root while it runs.
        // For a fork child the trampoline restores the child's own CR3.
        unsafe { crate::paging_setup::switch_cr3(self.root) };
        if let Some(family) = self.family.take() {
            crate::scheduler::resume_family(family);
        } else {
            let startup = STARTUP.lock().take().unwrap();
            match &self.tables {
                JobTables::Sdk(_) => crate::scheduler::begin_root(self.root, self.entry, USER_STACK_TOP, startup),
                JobTables::Direct(root) => crate::scheduler::begin_direct_root(root, self.entry, USER_STACK_TOP, startup),
            }
        }
        RING3_EXEC.store(true, Ordering::Relaxed);
        if let Some(completed) = remote.as_mut().filter(|r| r.reason == ap_user::Stop::Preempted) {
            self.preemptions += 1;
            if let Some(timer) = self.timer.as_mut() {
                timer.interrupt(&mut completed.frame.rip);
            }
        }
        user_timer::restore(self.timer.take());
        crate::scheduler::begin_desktop_slice();
        #[cfg(feature = "v8-runtime")]
        script::enter(restricted);
        let code = if (cancelled || abort) && self.linux.is_none() {
            // Resume only the kernel-side scheduler state. No more user
            // instructions may run after cancellation, even on a parked read.
            self.resume = None;
            REPORTED_EXIT.store(125, Ordering::Relaxed);
            0
        } else if let Some(linux) = self.linux.as_mut() {
            let stopped = linux.run(self.root, fs, cancelled || abort);
            #[cfg(feature = "test-kit")]
            linux.launch.yielded();
            if let Some(status) = stopped {
                REPORTED_EXIT.store(status, Ordering::Relaxed);
                self.linux = None;
            }
            0
        } else if let Some(mut completed) = remote {
            use orbita_abi::nr;
            if completed.reason == ap_user::Stop::Fault {
                syscall::FAULT_KILL_SENTINEL
            } else {
                // SAFETY: the AP restored its kernel CR3 and relinquished the
                // frame before collect(). No other processor uses this root.
                let finished = if completed.reason == ap_user::Stop::Preempted {
                    unsafe { syscall::tick_stopped(&completed.frame, crate::scheduler::timer_tick) }
                } else {
                    // Process trees and exec use the BSP's COW fault handler.
                    if matches!(completed.frame.rax, nr::PROCESS_FORK | nr::PROCESS_EXEC | nr::CONTEXT_RUN) {
                        self.local = true;
                    }
                    unsafe { syscall::dispatch_stopped(&mut completed.frame) }
                };
                if !finished && !syscall::switch_pending() {
                    self.resume = Some(completed.frame);
                }
                0
            }
        } else {
            #[cfg(feature = "v8-runtime")]
            let direct = self.resident.as_mut().map(|r| r.run(self.root, self.resume.take()));
            #[cfg(not(feature = "v8-runtime"))]
            let direct: Option<u64> = None;
            direct.unwrap_or_else(|| {
                if let Some(frame) = self.resume.take() {
                    syscall::request_switch(&frame);
                }
                // SAFETY: a fresh image or a kernel-owned resume frame, with live mappings.
                unsafe { context::enter(self.entry, USER_STACK_TOP) }
            })
        };
        #[cfg(feature = "v8-runtime")]
        script::enter(false);
        self.timer = crate::scheduler::park_desktop_slice();
        RING3_EXEC.store(false, Ordering::Relaxed);
        crate::paging_setup::restore_kernel_address_space();
        ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        // SAFETY: BSP has unwound and disabled the timer. Only the BSP
        // accesses the process scheduler's trampoline.
        if let Some(frame) = unsafe { syscall::take_pending_switch() } {
            self.resume = Some(frame);
        }
        self.slices += 1;
        let parked = BRIDGE.lock().as_ref().is_some_and(|b| b.parked.is_some());
        if self.resume.is_some() || parked || self.linux.is_some() {
            self.family = Some(crate::scheduler::park_family());
            self.exchange_abi();
            #[cfg(feature = "test-kit")]
            if let Some(linux) = self.linux.as_mut() { linux.end_turn(); }
            return None;
        }
        crate::scheduler::end_root();
        drop(StartupGuard);
        READ_DESCRIPTORS.lock().clear();
        self.exchange_abi();
        Some(if code == syscall::FAULT_KILL_SENTINEL {
            139
        } else {
            self.exit
        })
    }
}

/// Report proof from two distinct AP gates, never just from queue lengths.
fn observe(jobs: &VecDeque<Box<Job>>, job: &mut Job, interval: ap_user::Interval) {
    static OVERLAP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    let owner = job.bridge.as_ref().unwrap().owner;
    if job.last.is_none() {
        orbita_platform::log_line_fmt(format_args!(
            "desktop: ring3 {} pid={owner} apic={}", job.name, interval.cpu
        ));
    }
    job.last = Some(interval);
    if OVERLAP.load(Ordering::Relaxed) { return; }
    for other in jobs {
        let Some(previous) = other.last else { continue };
        let ticks = interval.overlap(previous);
        if ticks >= 10_000 {
            orbita_platform::log_line_fmt(format_args!(
                "desktop: ring3 overlap pid={owner} apic={} pid={} apic={} tsc={ticks}",
                interval.cpu, other.bridge.as_ref().unwrap().owner, previous.cpu
            ));
            OVERLAP.store(true, Ordering::Relaxed);
            break;
        }
    }
}

/// The volume is lent to at most one stopped family per desktop iteration.
pub(crate) fn poll_background(fs: &mut MemoryVolume, starting_frame: bool) -> Option<(String, Option<u64>, i64)> {
    let mut jobs = JOBS.lock();
    if jobs.is_empty() {
        return None;
    }
    let now = monotonic_ms();
    let workers = smp_ap::online_workers() as usize;
    // Prefer dedicated APs. With fewer than five logical processors
    // share workers with short raster jobs rather than waiting for a core.
    for slot in ap_user::admissions(workers, starting_frame).rev() {
        if jobs.iter().any(|j| j.worker == Some(slot)) { continue; }
        let Some(job) = jobs.iter_mut().find(|j| !j.local && j.worker.is_none() && j.ready(now)) else {
            break;
        };
        job.send(slot, now, fs);
    }
    let _reservation = NATIVE_EXECUTIONS.begin().ok()?;
    let (index, mut remote) = jobs.iter().enumerate().find_map(|(i, j)| {
        if let Some(slot) = j.worker {
            let pid = j.bridge.as_ref().unwrap().owner;
            ap_user::collect(slot, pid).map(|frame| (i, Some(frame)))
        } else {
            ((j.local || workers <= 1) && j.ready(now)).then_some((i, None))
        }
    })?;
    let mut job = jobs.remove(index)?;
    if let Some(result) = &mut remote {
        let slot = job.worker.take().unwrap();
        job.reclaim(slot);
        if let Some(write) = job.port.as_mut().unwrap().write.take() {
            if result.reason == ap_user::Stop::Request {
                if let Some(count) = job.files.commit(fs, write) {
                    result.frame.rax = count as u64;
                    result.reason = ap_user::Stop::Serviced;
                }
            }
        }
        observe(&jobs, &mut job, result.interval);
        if result.reason == ap_user::Stop::Serviced {
            job.resume = Some(result.frame);
            job.slices += 1;
            jobs.push_back(job);
            return None;
        }
    } else {
        job.local = true;
    }
    drop(jobs);
    let Some(status) = job.run_slice(fs, now, remote, false) else {
        #[cfg(feature = "v8-runtime")]
        if let Some(worker) = script::client::spawn(&mut job) {
            JOBS.lock().push_back(worker);
        }
        JOBS.lock().push_back(job);
        return None;
    };
    let bridge = job.bridge.as_ref().unwrap();
    #[cfg(feature = "v8-runtime")]
    if bridge.script.is_some() {
        // Private jobs never populate the terminal's last command or emit a
        // download/exit notification on navigation.
        #[cfg(feature = "web-online-trace")]
        if let Some(trace) = bridge.script.as_ref().and_then(|worker| worker.trace.as_ref()) {
            // One snapshot per browser worker. No serial I/O in its hot path.
            // Only the native, observed document worker owns the reserved
            // V8 callback exits. Never infer an OOM from a CPU exception.
            let stop = job.resident.as_ref().and_then(|r| r.stop_trace());
            let exit = match status {
                0 => 0,
                125 => 1,
                139 => 2,
                121 if stop.is_some() => 4,
                122 if stop.is_some() => 5,
                123 if stop.is_some() => 6,
                _ => 3,
            };
            if matches!(exit, 2 | 4..=6) && let Some(stop) = stop {
                orbita_platform::log_line_fmt(format_args!("web-online: v8-end {exit} {trace} stop {stop}"));
            } else {
                orbita_platform::log_line_fmt(format_args!("web-online: v8-end {exit} {trace}"));
            }
        }
        orbita_platform::log_line_fmt(format_args!("desktop: v8 worker stopped exit={status}"));
        job.tables.release();
        return None;
    }
    let window = bridge.window.or(bridge.reserved);
    let pid = job.bridge.as_ref().unwrap().owner;
    crate::drivers::pcm_clear(pid);
    let line = format!("{} exit={} slices={} pid={pid} ap_ticks={} ap_calls={}",
        job.name, status, job.slices, job.preemptions, job.port.as_ref().map_or(0, |p| p.count));
    orbita_platform::log_line_fmt(format_args!("desktop job {line}"));
    job.output.push(line.clone());
    *RESULT.lock() = Some(job.output.join("\n"));
    job.tables.release();
    Some((line, window, status))
}

// Only the registered browser may accept a frame in workspace mode. Check
// sizes before mapping caller memory on both the BSP and worker paths.
fn frame_len(workspace: bool, extended: bool, width: u64, height: u64) -> Option<usize> {
    use orbita_abi::nr;
    if workspace { nr::browser_frame_len(width, height) }
    else if extended { nr::window_frame_len(width, height) }
    else { nr::frame_len(width, height) }
}

fn copy_frame(workspace: bool, extended: bool, width: u64, height: u64, data: &[u8]) -> Option<BitmapWallpaper> {
    if workspace { BitmapWallpaper::from_browser_rgb24(width, height, data) }
    else if extended { BitmapWallpaper::from_window_rgb24(width, height, data) }
    else { BitmapWallpaper::from_rgb24(width, height, data) }
}

impl Bridge {
    // A browser workspace can publish only while processing one request.
    // Granting this capability must never grant the media mixer as well.
    fn accepts_frame(&self) -> bool {
        !self.inbox.closed() && if self.workspace {
            self.exchange.accepts_frame(self.workspace_name)
        } else {
            self.media
        }
    }

    fn accepts_icon(&self) -> bool {
        !self.workspace && !self.icon_set && !self.inbox.closed()
            && (self.view.is_some() || self.window.is_some())
    }

    fn stage_icon(&mut self, icon: WindowIcon) -> bool {
        if !self.accepts_icon() { return false; }
        self.icon_set = true;
        self.icon = Some(icon);
        true
    }

    fn stage_frame(&mut self, image: Arc<BitmapWallpaper>) -> bool {
        if !self.accepts_frame() { return false; }
        if self.workspace {
            self.exchange.stage_frame(self.workspace_name, image)
        } else {
            self.frame = Some(image);
            true
        }
    }

    fn mount(&mut self, view: NativeView) {
        self.labels = Labels::new(view.label_ids());
        self.media = view.accepts_frame();
        self.interactive_frame = view.interactive_frame();
        self.extended_input = false;
        self.window_commands.clear();
        self.frame = None;
        self.view = Some(view);
        if self.inbox.closed() {
            self.window = None;
            self.icon = None;
            self.icon_set = false;
        }
        self.inbox = Mailbox::default();
        self.clicked = false;
    }

    fn take_event(&mut self, now: u64) -> Option<u64> {
        let event = self.inbox.take(now)?;
        // Hover and configure events are not user activations. In particular,
        // a resize must not allow opening another app or modifying the clipboard.
        self.clicked = if self.extended_input {
            use orbita_abi::window::{CanvasInput, CanvasSample};
            matches!(CanvasSample::decode(event).map(|s| s.input),
                     Some(CanvasInput::Frame(PointerInput::Press { .. })))
        } else {
            event != 0 && event != u64::MAX
        };
        Some(event)
    }
}

pub(super) fn view_request(op: u64, r: orbita_abi::SyscallReq) -> u64 {
    use orbita_abi::nr;
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else {
        return u64::MAX;
    };
    #[cfg(feature = "v8-runtime")]
    if b.command { return u64::MAX; }
    let browser_audio = nr::browser_audio_allowed(b.workspace, b.workspace_name, b.inbox.closed());
    match op {
        nr::WORKSPACE_SHOW if r.a1 | r.a2 | r.a3 | r.a4 == 0 && b.workspace_name.is_some()
            && !b.workspace && b.window.is_none() && b.view.is_none() => {
            b.workspace = true;
            0
        }
        nr::WORKSPACE_RECV if b.workspace && !b.inbox.closed() && r.a3 == 0 && r.a4 == 0
            && r.a2 <= nr::WORKSPACE_LIMIT as u64 && user_range_ok(r.a1, r.a2) => {
            let Some(bytes) = b.exchange.receive(r.a2 as usize) else { return u64::MAX };
            // Only an explicit link activation may hand a downloaded movie
            // to the media player. Image loads and automatic refreshes cannot.
            b.clicked = b.workspace_name == Some("browser") && bytes.starts_with(b"link\n");
            // SAFETY: exclusive APP range with validated capacity.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), r.a1 as *mut u8, bytes.len()) };
            bytes.len() as u64
        }
        nr::WORKSPACE_SEND if b.workspace && !b.inbox.closed() && r.a3 == 0 && r.a4 == 0
            && r.a2 <= nr::WORKSPACE_LIMIT as u64 && user_range_ok(r.a1, r.a2) => {
            // SAFETY: the stopped caller's checked range is copied by reply.
            let packet = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            if b.exchange.reply(packet) { 0 } else { u64::MAX }
        }
        nr::BROWSER_AUDIO_PENDING if browser_audio && r.a1 | r.a2 | r.a3 | r.a4 == 0 => {
            crate::drivers::pcm_pending(b.owner).map_or(u64::MAX, |n| n as u64)
        }
        nr::MEDIA_AUDIO if (b.media || browser_audio) && !b.inbox.closed() && r.a4 == 0 => {
            let Some(n) = nr::pcm_bytes(r.a2, r.a3) else { return u64::MAX };
            if !user_range_ok(r.a1, n as u64) { return u64::MAX; }
            // SAFETY: stopped caller, bounded range. The mixer immediately copies it.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, n) };
            if crate::drivers::pcm_push(b.owner, r.a3 as u32, bytes) { 0 } else { u64::MAX }
        }
        nr::MEDIA_SILENCE if (b.media || browser_audio) && r.a1 | r.a2 | r.a3 | r.a4 == 0 => {
            crate::drivers::pcm_clear(b.owner);
            0
        }
        // Processed on the BSP, after reclaiming any same-quantum VIEW_SHOW
        // from an AP. Only this job's own bridge can carry these requests.
        nr::VIEW_WINDOW if !b.workspace && !b.inbox.closed()
            && (b.view.is_some() || b.window.is_some()) && b.window_commands.len() < 24 => {
            let Some(command) = WindowCommand::decode([r.a1, r.a2, r.a3, r.a4]) else {
                return u64::MAX;
            };
            if command == WindowCommand::EnableInput {
                if !b.interactive_frame || b.extended_input { return u64::MAX; }
                b.extended_input = true;
                b.clicked = false;
            }
            if matches!(command, WindowCommand::EnableKeyboard | WindowCommand::EnablePressure)
                && !b.extended_input
            {
                return u64::MAX;
            }
            b.window_commands.push_back(command);
            orbita_abi::window::ACCEPTED
        }
        nr::VIEW_ICON if b.accepts_icon() && nr::view_icon_valid(r.a2, r.a3, r.a4)
            && user_range_ok(r.a1, r.a2) => {
            // SAFETY: validated stopped owner, no user pointer survives parsing.
            let png = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            let Some(icon) = WindowIcon::parse(png) else { return u64::MAX };
            if b.stage_icon(icon) { 0 } else { u64::MAX }
        }
        nr::VIEW_FRAME if b.accepts_frame()
            && frame_len(b.workspace, b.extended_input, r.a3, r.a4) == Some(r.a2 as usize) && user_range_ok(r.a1, r.a2) => {
            // SAFETY: copy checked caller data to private storage before returning.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            let Some(pixels) = copy_frame(b.workspace, b.extended_input, r.a3, r.a4, bytes) else { return u64::MAX };
            if b.stage_frame(Arc::new(pixels)) { 0 } else { u64::MAX }
        }
        nr::NOTICE_POST if !b.inbox.closed() => {
            use orbita_abi::notification::{unpack, ACK};
            let Some((replace, title_len, body_len)) = unpack(r.a2, r.a4) else { return (-5i64) as u64 };
            // SAFETY: each non-empty address range is checked while the calling
            // process is stopped. Only owned copies survive this invocation.
            let Some(title) = (unsafe { user_text(r.a1, title_len as u64) }) else { return (-5i64) as u64 };
            let body = if body_len == 0 { "" } else {
                // SAFETY: same validation and address space as the summary.
                let Some(text) = (unsafe { user_text(r.a3, body_len as u64) }) else { return (-5i64) as u64 };
                text
            };
            b.notifications.post(monotonic_ms(), replace, title, body)
                .map_or_else(|err| err as u64, |id| ACK | u64::from(id))
        }
        nr::NOTICE_CLOSE if !b.inbox.closed() && r.a2 | r.a3 | r.a4 == 0 => {
            let Ok(id) = u32::try_from(r.a1) else { return (-5i64) as u64 };
            b.notifications.close(id).map_or_else(|err| err as u64, |()| orbita_abi::notification::ACK)
        }
        nr::VIEW_PASTE_PNG if b.factory_paint && b.extended_input
            && !b.workspace && !b.inbox.closed() && RING3_EXEC.load(Ordering::Relaxed) => {
            use orbita_ui::view_updates::PasteError;
            let Some(window) = b.window else { return u64::MAX };
            if r.a1 | r.a2 | r.a3 | r.a4 == 0 {
                return b.inbox.paste_png_len(b.owner, window).map_or(u64::MAX, |n| n as u64);
            }
            if r.a3 | r.a4 != 0 || r.a2 == 0 || r.a2 > nr::VIEW_PASTE_PNG_LIMIT as u64
                || !user_range_ok(r.a1, r.a2)
            {
                b.inbox.finish_clipboard();
                return u64::MAX;
            }
            let png = match b.inbox.take_paste_png(b.owner, window, r.a2 as usize) {
                Ok(png) => png,
                Err(PasteError::TooLarge) => return (-2i64) as u64,
                Err(PasteError::Unavailable) => return u64::MAX,
            };
            // SAFETY: the caller is suspended. Its entire destination was
            // validated, the grant is consumed and the source is immutable.
            unsafe { ptr::copy_nonoverlapping(png.as_ptr(), r.a1 as *mut u8, png.len()) };
            png.len() as u64
        }
        nr::VIEW_PASTE if b.extended_input && !b.workspace && !b.inbox.closed()
            && r.a2 <= nr::VIEW_COPY_LIMIT as u64 && r.a3 == 0 && r.a4 == 0
            && user_range_ok(r.a1, r.a2) => {
            use orbita_ui::view_updates::PasteError;
            let text = match b.inbox.take_paste(r.a2 as usize) {
                Ok(text) => text,
                Err(PasteError::TooLarge) => return (-2i64) as u64,
                Err(PasteError::Unavailable) => return u64::MAX,
            };
            // SAFETY: the owner is suspended. user_range_ok and take_paste
            // bound the entire write to the current process's mapped region.
            unsafe { ptr::copy_nonoverlapping(text.as_ptr(), r.a1 as *mut u8, text.len()) };
            text.len() as u64
        }
        nr::VIEW_COPY if (b.clicked || (b.extended_input && b.inbox.copy_permitted()))
            && b.copy.is_none() && !b.inbox.closed()
            && r.a2 <= nr::VIEW_COPY_LIMIT as u64 && r.a3 == 0 && r.a4 == 0 => {
            // SAFETY: user_text validates the caller's range. Copy it while
            // the owning process is suspended in its private address space.
            let Some(value) = (unsafe { user_text(r.a1, r.a2) }) else {
                return u64::MAX;
            };
            b.copy = Some(value.into());
            b.inbox.finish_clipboard();
            b.clicked = false;
            0
        }
        nr::VIEW_OPEN if b.clicked && b.open.is_none() && !b.inbox.closed()
            && r.a2 <= 16 && r.a4 <= 1024 => {
            // SAFETY: both ranges are checked by user_text. ViewOpen owns
            // the accepted argument before the process can run again.
            let Some(target) = (unsafe { user_text(r.a1, r.a2) }) else {
                return u64::MAX;
            };
            let Some(arg) = (unsafe { user_text(r.a3, r.a4) }) else {
                return u64::MAX;
            };
            if b.workspace && target != "video" { return u64::MAX; }
            let Some(open) = orbita_ui::shell::ViewOpen::parse(target, arg) else {
                return u64::MAX;
            };
            #[cfg(any(feature = "desktop-files-smoke", feature = "desktop-settings-smoke"))]
            orbita_platform::log_line_fmt(format_args!("desktop: SDK open {target}"));
            b.clicked = false;
            b.open = Some(open);
            0
        }
        nr::VIEW_PREFERENCE if r.a2 <= 48 && b.clicked && !b.inbox.closed() => {
            // SAFETY: validated bounded user text, copied before returning.
            let Some(setting) = (unsafe { user_text(r.a1, r.a2) }) else {
                return u64::MAX;
            };
            if !matches!(
                setting,
                "theme dark"
                    | "theme light"
                    | "panel bottom"
                    | "panel dock"
                    | "launcher grid"
                    | "launcher list"
                    | "cursor accent"
                    | "cursor white"
                    | "anim on"
                    | "anim off"
                    | "wallpaper"
                    | "sound on"
                    | "sound off"
            ) {
                return u64::MAX;
            }
            b.clicked = false;
            b.preference = Some(setting.into());
            0
        }
        nr::VIEW_SHOW if !b.workspace && r.a2 <= 512 * 1024 && user_range_ok(r.a1, r.a2) => {
            // SAFETY: validated user memory, no user pointer retained.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            let Some(view) = NativeView::parse(bytes) else {
                return u64::MAX;
            };
            b.mount(view);
            0
        }
        // On a single CPU SHOW and WAIT can run in one slice. The desktop
        // mounts the workspace only after the job first yields to it.
        nr::VIEW_EVENT | nr::VIEW_WAIT
            if (b.workspace || b.window.is_some() || b.view.is_some())
                && (op == nr::VIEW_EVENT
                    || (r.a2 == 0 && r.a3 == 0 && r.a4 == 0 && r.a1 <= 60_000)) =>
        {
            let now = monotonic_ms();
            if let Some(event) = b.take_event(now) {
                return event;
            }
            b.clicked = false;
            if let Some(alarm) = crate::scheduler::park_alarm(now) {
                b.inbox
                    .wait(now, if op == nr::VIEW_EVENT { 0 } else { r.a1 });
                b.inbox.limit_by_alarm(alarm);
                b.parked = Some(syscall::captured_frame());
                syscall::finish_ring3(0);
            }
            0
        }
        nr::VIEW_TEXT if r.a2 <= 48 && r.a4 <= 256 => {
            // SAFETY: user_text validates both ranges. Copy before returning.
            let Some(id) = (unsafe { user_text(r.a1, r.a2) }) else {
                return u64::MAX;
            };
            let Some(label) = (unsafe { user_text(r.a3, r.a4) }) else {
                return u64::MAX;
            };
            if b.labels.set(id, label) { 0 } else { u64::MAX }
        }
        nr::VIEW_PATCH
            if r.a3 == 0
                && r.a4 == 0
                && (4..=PATCH_LIMIT as u64).contains(&r.a2)
                && user_range_ok(r.a1, r.a2) =>
        {
            // SAFETY: validated bounded APP bytes, all accepted values are copied.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            if b.labels.apply(bytes).is_some() {
                0
            } else {
                u64::MAX
            }
        }
        _ => u64::MAX,
    }
}

/// Mount SDK controls outside the job lock and volume borrow.
pub(crate) fn mount_workspace(desktop: &mut Desktop) -> bool {
    let pending = JOBS.lock().iter().find_map(|j| {
        let b = j.bridge.as_ref()?;
        (b.workspace && b.window.is_none() && !b.inbox.closed())
            .then(|| (b.owner, b.workspace_name.unwrap(), b.argument.clone(), b.reserved, b.started))
    });
    let Some((pid, name, arg, reserved, started)) = pending else { return false };
    // A launcher may have closed its window while the package was loading.
    // Only terminal-initiated jobs can allocate a new window here.
    let id = match reserved {
        Some(id) => desktop.windows.iter().any(|w| w.id == id && w.owner == Some(pid) && !w.closing)
            .then_some(id),
        None => desktop.mount_workspace(pid, name, arg.as_deref()),
    };
    if let Some(b) = JOBS.lock().iter_mut().filter_map(|j| j.bridge.as_mut()).find(|b| b.owner == pid) {
        b.window = id;
        if id.is_none() { b.inbox.poll(false, || None); }
    }
    orbita_platform::log_line_fmt(format_args!("desktop: workspace {name} pid={pid} window={id:?} mount_ms={}",
        monotonic_ms().saturating_sub(started)));
    true
}

/// Only an already displayed local window can lend its ordinary poll to
/// the end of layout. Do not delay AP completions, runnable peers or an
/// earlier queued action. Re-evaluate the same conditions after routing.
#[cfg(feature = "desktop-input-turn")]
pub(crate) fn button_owner(desktop: &Desktop, down: bool, routed: Option<f64>) -> Option<(u32, u64)> {
    let focused = desktop.focused?;
    let window = desktop.windows.iter().find(|w| w.id == focused && !w.closing && !w.minimized)?;
    let pid = window.owner?;
    let jobs = JOBS.lock();
    let now = monotonic_ms();
    let mut found = false;
    for job in jobs.iter() {
        let bridge = job.bridge.as_ref()?;
        if job.worker.is_some() {
            return None;
        }
        if bridge.owner != pid {
            if job.ready(now) {
                return None;
            }
            continue;
        }
        if found || !job.local || job.linux.is_none() || bridge.workspace
            || bridge.window != Some(focused) || !bridge.extended_input || !bridge.interactive_frame
            || bridge.frame.is_some() || bridge.view.is_some() || bridge.inbox.closed()
        {
            return None;
        }
        if let Some(stamp) = routed {
            if bridge.inbox.queued_mouse_button(stamp) != Some(down) {
                return None;
            }
        } else if bridge.inbox.ready(now) {
            return None;
        }
        found = true;
    }
    found.then_some((pid, focused))
}

/// Make newly routed canvas events visible to the next scheduler admission.
/// The desktop has finished routing input and no process code runs here.
pub(crate) fn poll_canvas_input(desktop: &mut Desktop, input: Option<f64>) {
    for b in JOBS.lock().iter_mut().filter_map(|job| job.bridge.as_mut()) {
        if !b.workspace && b.extended_input && !b.inbox.closed()
            && let Some(id) = b.window
        {
            if b.factory_paint {
                desktop.bind_paint_paste(id, b.owner);
            }
            desktop.poll_canvas_input(id, b.owner, &mut b.inbox, input);
        }
    }
}

/// Exchange owned updates between quanta. The last flag requests an input
/// handoff after layout only when an opted-in canvas is mounted.
pub(crate) fn sync_windows(
    desktop: &mut Desktop,
    closed: Option<u64>,
    fs: &mut MemoryVolume,
    input: Option<f64>,
) -> (bool, Option<f64>, bool) {
    if let Some(id) = closed {
        desktop.close(id);
    }
    let mut dirty = closed.is_some();
    let mut response: Option<f64> = None;
    let mut canvas_active = false;
    for job in JOBS.lock().iter_mut() {
        let b = job.bridge.as_mut().unwrap();
        #[cfg(feature = "desktop-tcp-progress")]
        if let Some(session) = &mut job.linux {
            session.reading.set_rate(desktop.settings.animation_hz);
        }
        if b.view.is_some() && b.window.is_none() {
            b.window = Some(if let Some(id) = b.reserved.take() {
                id
            } else {
                let interactive = job.linux.is_some() || b.view.as_ref().is_some_and(NativeView::interactive_frame);
                let id = desktop.open_native_view(&job.name, interactive);
                desktop.windows.last_mut().unwrap().owner = Some(b.owner);
                id
            });
            orbita_platform::log_line_fmt(format_args!(
                "desktop: native window opened {} pid={} mount_ms={}",
                job.name, b.owner, monotonic_ms().saturating_sub(b.started)
            ));
        }
        let Some(id) = b.window else { continue };
        dirty |= b.notifications.sync(desktop, b.owner, id, &job.name);
        let Some(window) = desktop
            .windows
            .iter_mut()
            .find(|w| w.id == id && !w.closing)
        else {
            b.inbox.poll(false, || None);
            continue;
        };
        if b.workspace {
            if let Some(open) = b.open.take() {
                desktop.queue_view_open(open);
                dirty = true;
                continue;
            }
            if let Some((reply, image)) = b.exchange.collect_with_frame() {
                dirty |= window.app.workspace_reply(reply, image);
            }
            if let Some(endpoint) = window.app.endpoint_mut() {
                if b.exchange.idle() && let Some(packet) = endpoint.take() {
                    if b.exchange.send(packet) {
                        b.inbox.poll_timed(true, input, || Some(1));
                    }
                }
            }
            continue;
        }
        let mut updated = false;
        if let Some(update) = b.view.take() {
            window.publish(update, fs);
            updated = true;
        }
        if window.owner != Some(b.owner) {
            b.inbox.poll(false, || None);
            continue;
        }
        if !b.window_commands.is_empty() {
            for command in b.window_commands.drain(..) {
                dirty |= desktop.window_command(id, b.owner, command);
            }
        }
        if b.factory_paint {
            desktop.bind_paint_paste(id, b.owner);
        }
        let Some(window) = desktop.windows.iter_mut().find(|w| w.id == id && !w.closing) else {
            b.inbox.poll(false, || None);
            continue;
        };
        let App::Native(view) = &mut window.app else {
            continue;
        };
        if let Some(icon) = b.icon.take() {
            window.icon = Some(icon);
            updated = true;
        }
        if let Some(image) = b.frame.take() {
            if job.name == "images" {
                let (w, h) = image.dimensions();
                orbita_platform::log_line_fmt(format_args!("desktop: media image {w}x{h}"));
            }
            let presented = view.present_frame(image);
            updated |= presented;
            #[cfg(feature = "desktop-usb-profile")]
            if presented && let Some(session) = job.linux.as_mut() {
                session.profile_presented(b.owner);
            }
        }
        if let Some(pref) = b.preference.take() {
            let _ = Desktop::shell_command(&mut desktop.settings, &pref);
            crate::gui::log_desktop(format_args!("desktop: preference {pref}"));
            updated = true;
        }
        for (key, label) in b.labels.drain() {
            #[cfg(any(
                feature = "desktop-job-smoke",
                feature = "desktop-calculator-smoke",
                feature = "desktop-about-smoke",
                feature = "desktop-monitor-smoke",
                feature = "desktop-files-smoke",
                feature = "desktop-settings-smoke",
                feature = "desktop-images-smoke",
            ))]
            crate::gui::log_desktop(format_args!("desktop: label updated {key} {label}"));
            view.text(key, label);
            updated = true;
        }
        // Refill a mailbox freed by the last slice even when layout is skipped.
        // A busy mailbox leaves the next operation in the window's queue.
        view.poll_events(&mut b.inbox, input);
        canvas_active |= b.extended_input && !b.inbox.closed() && view.interactive_frame();
        if let Some(text) = b.copy.take() {
            let _ = desktop.ui.clipboard.set_text(&text);
            #[cfg(feature = "desktop-calculator-smoke")]
            orbita_platform::log_line_fmt(format_args!("desktop: clipboard bytes={}", text.len()));
        }
        if let Some(open) = b.open.take() {
            // No SystemPort call while the job queue and RAM volume are borrowed.
            desktop.queue_view_open(open);
            updated = true;
        }
        if updated {
            dirty = true;
            if let Some(start) = b.inbox.response_time() {
                response = Some(response.map_or(start, |earlier| earlier.min(start)));
            }
        }
    }
    (dirty, response, canvas_active)
}
