//! One native family owns the shared ELF region between desktop frames.
use super::*;
use orbita_arch_x86_64::{syscall, user_timer};
use orbita_process::native_lifetime::Execution;

struct Job {
    _reservation: Execution<'static>,
    _startup: StartupGuard,
    name: String,
    entry: u64,
    timer: Option<user_timer::Registration>,
    slices: u64,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);
static RESULT: Mutex<Option<String>> = Mutex::new(None);

/// Do not switch desktop identities while a native process owns handles.
pub(crate) fn account_switch_allowed() -> bool {
    JOB.lock().is_none()
}

pub(crate) fn clear_job_result() {
    RESULT.lock().take();
}

pub(crate) fn job_status() -> String {
    if let Some(job) = JOB.lock().as_ref() {
        return format!("{} running ({})", job.name, job.slices);
    }
    RESULT.lock().clone().unwrap_or_else(|| String::from("idle"))
}

pub(crate) fn start_background(name: &str, net: String, payload: &[u8], startup: Startup) -> Result<String, String> {
    let root = crate::paging_setup::current_user_pml4().ok_or("bg: ring 3 unavailable")?;
    if !user_timer::available() { return Err(String::from("bg: LAPIC unavailable")); }
    let reservation = NATIVE_EXECUTIONS.begin().map_err(|_| String::from("bg: native slot busy"))?;
    let entry = load_elf(payload).map_err(|e| format!("bg: invalid ELF ({e:?})"))?;
    CONSOLE_INPUT.lock().clear();
    *CHILD_OUTPUT.lock() = None;
    *NET_INFO.lock() = net;
    STDOUT.lock().clear();
    READ_DESCRIPTORS.lock().clear();
    REPORTED_EXIT.store(NO_EXIT, Ordering::Relaxed);
    let pid = startup.pid;
    *BRIDGE.lock() = Some(Bridge {
        owner: pid, window: None, view: None, labels: Vec::new(), event: None, parked: None,
        wake_ms: None, wake_pending: false, clicked: false, preference: None,
    });
    crate::scheduler::begin_root(root, entry, USER_STACK_TOP, startup);
    *JOB.lock() = Some(Job {
        _reservation: reservation, _startup: StartupGuard,
        name: String::from(name), entry, timer: None, slices: 0,
    });
    Ok(format!("{name} started pid={pid}"))
}

/// The volume is lent to the guest only for this quantum.
pub(crate) fn poll_background(fs: &mut MemoryVolume) -> Option<String> {
    let mut job = JOB.lock().take()?;
    if let Some(bridge) = BRIDGE.lock().as_mut() {
        if bridge.parked.is_some() && bridge.event.is_none() && !bridge.wake_pending {
            *JOB.lock() = Some(job);
            return None;
        }
        if let Some(frame) = bridge.parked.take() {
            bridge.wake_pending = false;
            syscall::request_switch(&frame);
        }
    }
    ABI_FS.store(fs, Ordering::Relaxed);
    crate::paging_setup::enter_user_address_space();
    RING3_EXEC.store(true, Ordering::Relaxed);
    user_timer::restore(job.timer.take());
    crate::scheduler::desktop_slice(true);
    // SAFETY: the reservation pins the loaded image. Later calls restore the
    // scheduler's pending kernel-owned frame including CR3 and FPU.
    let code = unsafe { syscall::enter_ring3(job.entry, USER_STACK_TOP) };
    job.timer = user_timer::snapshot();
    crate::scheduler::desktop_slice(false);
    user_timer::stop();
    RING3_EXEC.store(false, Ordering::Relaxed);
    crate::paging_setup::restore_kernel_address_space();
    ABI_FS.store(ptr::null_mut(), Ordering::Relaxed);
    job.slices += 1;
    if syscall::switch_pending() || BRIDGE.lock().as_ref().is_some_and(|b| b.parked.is_some()) {
        *JOB.lock() = Some(job);
        return None;
    }
    crate::scheduler::end_root();
    READ_DESCRIPTORS.lock().clear();
    let status = if code == syscall::FAULT_KILL_SENTINEL { 139 } else { REPORTED_EXIT.load(Ordering::Relaxed) };
    let line = format!("{} exit={} slices={}", job.name, status, job.slices);
    orbita_platform::log_line_fmt(format_args!("desktop job {line}"));
    let mut lines = core::mem::take(&mut *STDOUT.lock());
    lines.push(line.clone());
    *RESULT.lock() = Some(lines.join("\n"));
    Some(line)
}

use orbita_ui::{apps::{App, AppKind, native::NativeView}, shell::Desktop};

struct Bridge {
    owner: u32,
    window: Option<u64>,
    view: Option<NativeView>,
    labels: Vec<(String, String)>,
    event: Option<u64>,
    parked: Option<syscall::ResumeFrame>,
    wake_ms: Option<u64>,
    wake_pending: bool,
    clicked: bool,
    preference: Option<String>,
}
static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

pub(super) fn view_request(op: u64, r: orbita_abi::SyscallReq) -> u64 {
    use orbita_abi::nr;
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else { return u64::MAX };
    match op {
        nr::VIEW_PREFERENCE if r.a2 <= 48 && b.clicked => {
            // SAFETY: validated bounded user text, copied before returning.
            let Some(setting) = (unsafe { user_text(r.a1, r.a2) }) else { return u64::MAX };
            if !matches!(setting, "theme dark" | "theme light" | "panel bottom" | "panel dock"
                | "launcher grid" | "launcher list" | "cursor accent" | "cursor white"
                | "anim on" | "anim off" | "wallpaper" | "sound on" | "sound off") {
                return u64::MAX;
            }
            b.clicked = false;
            b.preference = Some(setting.into());
            0
        }
        nr::VIEW_SHOW if r.a2 <= 512 * 1024 && user_range_ok(r.a1, r.a2) => {
            // SAFETY: validated user memory, no user pointer retained.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            let Some(view) = NativeView::parse(bytes) else { return u64::MAX };
            b.view = Some(view);
            b.labels.clear();
            b.event = None;
            b.wake_ms = None;
            b.wake_pending = false;
            0
        }
        nr::VIEW_EVENT if b.window.is_some() || b.view.is_some() => {
            if let Some(event) = b.event.take() {
                b.wake_ms = None;
                return event;
            }
            if crate::scheduler::can_park() {
                let mut frame = syscall::captured_frame();
                frame.rax = 0;
                b.parked = Some(frame);
                syscall::finish_ring3(0);
            }
            0
        }
        nr::VIEW_WAIT if (b.window.is_some() || b.view.is_some())
            && r.a2 == 0 && r.a3 == 0 && r.a4 == 0 && r.a1 <= 60_000 => {
            if let Some(event) = b.event.take() {
                b.wake_ms = None;
                return event;
            }
            b.wake_ms = (r.a1 > 0).then(|| super::abi_time_ms().saturating_add(r.a1));
            b.wake_pending = false;
            if crate::scheduler::can_park() {
                let mut frame = syscall::captured_frame();
                frame.rax = 0;
                b.parked = Some(frame);
                syscall::finish_ring3(0);
            }
            0
        }
        nr::VIEW_TEXT if r.a2 <= 48 && r.a4 <= 256 && b.labels.len() < 32 => {
            // SAFETY: user_text validates both ranges. Copy before returning.
            let Some(id) = (unsafe { user_text(r.a1, r.a2) }) else { return u64::MAX };
            let Some(label) = (unsafe { user_text(r.a3, r.a4) }) else { return u64::MAX };
            b.labels.push((id.into(), label.into()));
            0
        }
        _ => u64::MAX,
    }
}

/// Exchange owned updates at the desktop boundary. No app code runs here.
pub(crate) fn sync_window(desktop: &mut Desktop, finished: bool) -> bool {
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut() else { return false };
    if finished {
        if let Some(id) = b.window { desktop.close(id); }
        *guard = None;
        return true;
    }
    if b.view.is_some() && b.window.is_none() {
        b.window = Some(desktop.open(AppKind::Native, None));
        orbita_platform::log_line("desktop: native window opened");
    }
    let Some(id) = b.window else { return false };
    let Some(window) = desktop.windows.iter_mut().find(|w| w.id == id && !w.closing) else {
        b.event = Some(u64::MAX);
        b.wake_ms = None;
        return true;
    };
    if b.parked.is_some()
        && b.event.is_none()
        && b.wake_ms.is_some_and(|deadline| super::abi_time_ms() >= deadline)
    {
        b.wake_ms = None;
        b.wake_pending = true;
        return true;
    }
    let App::Native(view) = &mut window.app else { return false };
    let dirty = b.view.is_some() || !b.labels.is_empty() || b.preference.is_some();
    if let Some(pref) = b.preference.take() {
        let _ = Desktop::shell_command(&mut desktop.settings, &pref);
        orbita_platform::log_line_fmt(format_args!("desktop: preference {pref}"));
    }
    if let Some(mut update) = b.view.take() {
        // User designs are versioned by the original layout and action table.
        // Missing or malformed overrides always fall back to this new view.
        let _ = update.reload(desktop.sys.as_mut());
        *view = update;
    }
    for (key, label) in b.labels.drain(..) {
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
        view.text(&key, label);
    }
    if b.event.is_none() {
        b.event = view.take_action();
        if b.event.is_some() { b.wake_ms = None; b.clicked = true; }
    }
    dirty
}
