//! Independent desktop process families. Only the BSP enters ring 3.
//! Each quantum lends the ABI globals to one family and returns them before
//! polling input, composing a frame or serving a synchronous shell command.
use super::*;
use alloc::{boxed::Box, collections::VecDeque};
use orbita_arch_x86_64::{syscall, user_timer};
use orbita_mm::paging::{UserSpaceLayout, map_private_user_space};
use orbita_ui::{
    apps::{App, native::NativeView},
    shell::Desktop,
    view_updates::{Labels, Mailbox, PATCH_LIMIT},
};

const MAX_JOBS: usize = 8;
static JOBS: Mutex<VecDeque<Box<Job>>> = Mutex::new(VecDeque::new());
static RESULT: Mutex<Option<String>> = Mutex::new(None);
static BRIDGE: Mutex<Option<Box<Bridge>>> = Mutex::new(None);

struct Job {
    name: String,
    root: u64,
    tables: CloneFrames,
    entry: u64,
    slices: u64,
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
    window: Option<u64>,
    view: Option<NativeView>,
    labels: Labels,
    inbox: Mailbox,
    parked: Option<syscall::ResumeFrame>,
    clicked: bool,
    preference: Option<String>,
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
            format!("{} {state} ({}) pid={}", job.name, job.slices, b.owner)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn start_background(
    name: &str,
    net: String,
    payload: &[u8],
    startup: Startup,
) -> Result<String, String> {
    let source = crate::paging_setup::current_user_pml4().ok_or("bg: ring 3 unavailable")?;
    if !user_timer::available() {
        return Err(String::from("bg: LAPIC unavailable"));
    }
    if JOBS.lock().len() >= MAX_JOBS {
        return Err(String::from("bg: desktop job limit reached"));
    }
    let _reservation = NATIVE_EXECUTIONS
        .begin()
        .map_err(|_| String::from("bg: native execution busy"))?;
    let layout = UserSpaceLayout {
        base: crate::paging_setup::APP_REGION_BASE,
        size: crate::paging_setup::APP_REGION_SIZE as u64,
    };
    let pages = layout.size / orbita_mm::PAGE_SIZE as u64;
    if crate::scheduler::available_frames() < pages + 3 + pages.div_ceil(512) {
        return Err(String::from("bg: insufficient physical memory"));
    }
    let mut tables = CloneFrames::new();
    let mut data = CloneFrames::new();
    let Some(root) = map_private_user_space(&mut tables, source, layout, |_, _| data.alloc_frame())
    else {
        data.release();
        tables.release();
        return Err(String::from("bg: address space allocation failed"));
    };
    // SAFETY: the private mapping changes only the reserved APP range. The
    // ELF payload, kernel stack and all kernel allocations remain mapped.
    unsafe { crate::paging_setup::switch_cr3(root) };
    let result = load_elf(payload);
    crate::paging_setup::restore_kernel_address_space();
    let entry = match result {
        Ok(entry) => entry,
        Err(e) => {
            data.release();
            tables.release();
            return Err(format!("bg: invalid ELF ({e:?})"));
        }
    };
    // From here the root's COW teardown owns all leaf frames. Release only
    // the temporary rollback list, never the pages it describes.
    drop(data);
    let pid = startup.pid;
    let job = Box::new(Job {
        name: name.into(),
        root,
        tables,
        entry,
        slices: 0,
        family: None,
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
            ..Default::default()
        })),
    });
    JOBS.lock().push_back(job);
    Ok(format!("{name} started pid={pid}"))
}

impl Job {
    fn ready(&self, now: u64) -> bool {
        let b = self.bridge.as_ref().unwrap();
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

    fn run_slice(&mut self, fs: &mut MemoryVolume, now: u64) -> Option<i64> {
        let b = self.bridge.as_mut().unwrap();
        if let Some(mut frame) = b.parked.take() {
            frame.rax = b.take_event(now).expect("runnable parked window");
            self.resume = Some(frame);
        }
        if let Some(frame) = self.resume.take() {
            syscall::request_switch(&frame);
        }
        self.exchange_abi();
        ABI_FS.store(fs, Ordering::Relaxed);
        // SAFETY: only this job can access the private root while it runs.
        // For a fork child the trampoline restores the child's own CR3.
        unsafe { crate::paging_setup::switch_cr3(self.root) };
        if let Some(family) = self.family.take() {
            crate::scheduler::resume_family(family);
        } else {
            let startup = STARTUP.lock().take().unwrap();
            crate::scheduler::begin_root(self.root, self.entry, USER_STACK_TOP, startup);
        }
        RING3_EXEC.store(true, Ordering::Relaxed);
        user_timer::restore(self.timer.take());
        crate::scheduler::desktop_slice(true);
        // SAFETY: a fresh ELF or a kernel-owned resume frame, with live mappings.
        let code = unsafe { syscall::enter_ring3(self.entry, USER_STACK_TOP) };
        self.timer = user_timer::snapshot();
        crate::scheduler::desktop_slice(false);
        user_timer::stop();
        RING3_EXEC.store(false, Ordering::Relaxed);
        crate::paging_setup::restore_kernel_address_space();
        ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
        // SAFETY: BSP has unwound and disabled the timer. No other job has entered.
        self.resume = unsafe { syscall::take_pending_switch() };
        self.slices += 1;
        let parked = BRIDGE.lock().as_ref().is_some_and(|b| b.parked.is_some());
        if self.resume.is_some() || parked {
            self.family = Some(crate::scheduler::park_family());
            self.exchange_abi();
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

/// The volume is lent to at most one runnable family per desktop iteration.
pub(crate) fn poll_background(fs: &mut MemoryVolume) -> Option<(String, Option<u64>)> {
    let mut jobs = JOBS.lock();
    if jobs.is_empty() {
        return None;
    }
    let now = monotonic_ms();
    let index = jobs.iter().position(|j| j.ready(now))?;
    let _reservation = NATIVE_EXECUTIONS.begin().ok()?;
    let mut job = jobs.remove(index)?;
    drop(jobs);
    let Some(status) = job.run_slice(fs, now) else {
        JOBS.lock().push_back(job);
        return None;
    };
    let window = job.bridge.as_ref().unwrap().window;
    let line = format!("{} exit={} slices={}", job.name, status, job.slices);
    orbita_platform::log_line_fmt(format_args!("desktop job {line}"));
    job.output.push(line.clone());
    *RESULT.lock() = Some(job.output.join("\n"));
    job.tables.release();
    Some((line, window))
}

impl Bridge {
    fn take_event(&mut self, now: u64) -> Option<u64> {
        let event = self.inbox.take(now)?;
        self.clicked = event != 0 && event != u64::MAX;
        Some(event)
    }
}

pub(super) fn view_request(op: u64, r: orbita_abi::SyscallReq) -> u64 {
    use orbita_abi::nr;
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else {
        return u64::MAX;
    };
    match op {
        nr::VIEW_PREFERENCE if r.a2 <= 48 && b.clicked => {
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
        nr::VIEW_SHOW if r.a2 <= 512 * 1024 && user_range_ok(r.a1, r.a2) => {
            // SAFETY: validated user memory, no user pointer retained.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            let Some(view) = NativeView::parse(bytes) else {
                return u64::MAX;
            };
            b.labels = Labels::new(view.label_ids());
            b.view = Some(view);
            if b.inbox.closed() {
                b.window = None;
            }
            b.inbox = Mailbox::default();
            b.clicked = false;
            0
        }
        nr::VIEW_EVENT | nr::VIEW_WAIT
            if (b.window.is_some() || b.view.is_some())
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

/// Exchange owned updates between quanta. No process code runs here.
pub(crate) fn sync_windows(
    desktop: &mut Desktop,
    closed: Option<u64>,
    fs: &mut MemoryVolume,
) -> bool {
    if let Some(id) = closed {
        desktop.close(id);
    }
    let mut dirty = closed.is_some();
    for job in JOBS.lock().iter_mut() {
        let b = job.bridge.as_mut().unwrap();
        if b.view.is_some() && b.window.is_none() {
            b.window = Some(desktop.open_native(&job.name));
            orbita_platform::log_line_fmt(format_args!(
                "desktop: native window opened {} pid={}",
                job.name, b.owner
            ));
        }
        let Some(id) = b.window else { continue };
        let Some(window) = desktop
            .windows
            .iter_mut()
            .find(|w| w.id == id && !w.closing)
        else {
            b.inbox.poll(false, || None);
            continue;
        };
        if let Some(update) = b.view.take() {
            window.publish(update, fs);
            dirty = true;
        }
        let App::Native(view) = &mut window.app else {
            continue;
        };
        if let Some(pref) = b.preference.take() {
            let _ = Desktop::shell_command(&mut desktop.settings, &pref);
            orbita_platform::log_line_fmt(format_args!("desktop: preference {pref}"));
            dirty = true;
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
            orbita_platform::log_line_fmt(format_args!("desktop: label updated {key} {label}"));
            view.text(key, label);
            dirty = true;
        }
        b.inbox.poll(true, || view.take_action());
    }
    dirty
}
