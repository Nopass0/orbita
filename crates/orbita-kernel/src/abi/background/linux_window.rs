//! Private graphical processes. A single kernel job owns its process tree,
//! private Wayland display, input mailbox and window. The application cannot
//! select the source volume, access the Orbita ABI, or replace its identity.
mod check;
#[cfg(feature = "desktop-tcp-reopen")]
mod recent;
#[cfg(feature = "desktop-tcp-reopen")]
pub(crate) use recent::collect_recent_program;
#[cfg(feature = "desktop-usb-child-proof")]
mod child_proof;
mod file;
#[cfg(feature = "desktop-input-work")]
mod gesture_work;
#[cfg(feature = "desktop-input-work")]
use crate::abi::foreign::source::micros as input_micros;
#[cfg(feature = "desktop-usb-key-proof")]
mod key_proof;
#[cfg(feature = "desktop-usb-profile")]
mod profile;
#[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
mod source;
#[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
pub(crate) use source::start_source;
#[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
pub(crate) use source::start_mounted;
#[cfg(feature = "desktop-usb-files")]
pub(crate) use source::start_mounted_tcp;
#[cfg(feature = "desktop-usb-files")]
use orbita_linux_abi::runtime::wayland::SourceTcp;
#[cfg(feature = "test-kit")]
mod launch;
mod delivery;
pub(crate) use delivery::register;
pub(super) mod network;

use super::{
    BRIDGE, BitmapWallpaper, Bridge, Channel, JOBS, NativeView, PointerInput, WindowCommand,
    WindowIcon, foreign::desktop, launch, monotonic_ms,
};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use orbita_abi::window::{CanvasInput, Decorations};
use orbita_fs::{DesktopGrant, MemoryVolume};
use orbita_linux_abi::{
    image::command::WindowProgram,
    kernel::{Notices, Sound},
    profile::{COMMAND, PACKAGE, Telegram},
    runtime::wayland::{Desktop, ParkedDesktop, WindowFailure},
};
use orbita_platform::{log_line, log_line_fmt};
use orbita_process::startup::Startup;
use orbita_ui::system::DesktopProgram;
use spin::Mutex;

static ART: Mutex<Option<WindowIcon>> = Mutex::new(None);
const NAME: &str = "telegram";

fn port<T>(f: impl FnOnce(&mut Bridge) -> T) -> Option<T> {
    let mut slot = BRIDGE.lock();
    let b = slot.as_mut().filter(|b| !b.inbox.closed())?;
    Some(f(b))
}

/// Register the process services even without a Telegram volume. A command
/// has no window bridge and no per-job sound, notification or TCP grant.
pub(crate) fn install(heap_bytes: usize) -> bool {
    let notices = Notices {
        post: |id, title, body| {
            port(|b| b.notifications.post(monotonic_ms(), id, title, body)).ok_or(-13)?
        },
        close: |id| port(|b| b.notifications.close(id)).ok_or(-13)?,
    };
    let sound = Sound {
        pending: || port(|b| crate::drivers::pcm_pending(b.owner)).flatten(),
        send: |pcm, rate| {
            let Some(size) = pcm.len().checked_mul(2) else {
                return false;
            };
            if orbita_abi::nr::pcm_bytes(pcm.len() as u64, rate as u64) != Some(size) {
                return false;
            }
            // SAFETY: i16 has no padding. The immutable slice is borrowed
            // only while the driver copies a bounded number of samples.
            let data = unsafe { core::slice::from_raw_parts(pcm.as_ptr().cast::<u8>(), size) };
            port(|b| crate::drivers::pcm_push(b.owner, rate, data)).unwrap_or(false)
        },
        clear: || {
            port(|b| crate::drivers::pcm_clear(b.owner));
        },
    };
    desktop::install(notices, sound, heap_bytes)
}

pub(crate) fn icon(name: &str) -> Option<WindowIcon> {
    if name != NAME {
        return None;
    }
    ART.lock().clone()
}

pub(crate) fn registered(fs: &MemoryVolume) -> bool {
    delivery::available(fs)
}

pub(crate) fn status(name: &str, fs: &MemoryVolume) -> DesktopProgram {
    if name != NAME || !registered(fs) {
        return DesktopProgram::Missing;
    }
    JOBS.lock()
        .iter()
        .find(|job| job.linux.as_ref().is_some_and(Session::telegram))
        .and_then(|job| job.bridge.as_ref())
        .map_or(DesktopProgram::Ready, |b| DesktopProgram::Running(b.owner))
}

pub(crate) fn start(
    fs: &MemoryVolume,
    uid: u32,
    reserved: Option<u64>,
    tcp: bool,
) -> Result<u32, String> {
    start_profile(fs, uid, reserved, tcp, None)
}

/// One explicit, offline launch. Neither a folder name nor a path supplied
/// by Telegram can be used to choose or renew the directory grant.
pub(crate) fn start_in(
    fs: &MemoryVolume,
    uid: u32,
    folder: DesktopGrant,
) -> Result<u32, String> {
    start_profile(fs, uid, None, false, Some(folder))
}

fn start_profile(
    fs: &MemoryVolume,
    uid: u32,
    reserved: Option<u64>,
    tcp: bool,
    folder: Option<DesktopGrant>,
) -> Result<u32, String> {
    if tcp && folder.is_some() {
        return Err("Telegram data access requires an offline session".into());
    }
    let uid = if uid == 0 { 1000 } else { uid };
    let mut startup =
        Startup::new(NAME, core::iter::empty(), core::iter::empty())?.with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    if JOBS.lock().iter().any(|j| j.linux.as_ref().is_some_and(Session::telegram)) {
        return Err("Telegram is already running".into());
    }
    let mut job = Session::new(delivery::open(fs)?, tcp, fs.desktop_epoch());
    job.telegram_home = folder;
    #[cfg(feature = "test-kit")]
    crate::gui::between::SUBMISSION.reset(0);
    launch(
        NAME,
        String::new(),
        &[],
        startup,
        reserved,
        Some(job),
        #[cfg(feature = "v8-runtime")]
        None,
    )
}

/// Launch an independent, offline Wayland program. A fixed job identifier
/// prevents images named like workspaces from claiming their UI actions.
pub(crate) fn start_window(
    file: orbita_shell::WindowSource<'_>,
    args: &[String],
    uid: u32,
    fs: &MemoryVolume,
    folder: Option<DesktopGrant>,
) -> Result<u32, String> {
    let program = file::Window::select(file)?;
    queue_window(program, args, uid, fs, folder)
}

fn queue_window(
    program: file::Window, args: &[String], uid: u32,
    fs: &MemoryVolume, folder: Option<DesktopGrant>,
) -> Result<u32, String> {
    let access = folder.map_or(Admission::Private, Admission::Folder);
    enqueue(program, args, uid, fs, access)
}

fn enqueue(
    program: file::Window, args: &[String], uid: u32,
    fs: &MemoryVolume, access: Admission,
) -> Result<u32, String> {
    let mut startup = Startup::new("wayland", args.iter().map(String::as_str), [])?
        .with_identity(uid, uid);
    startup.bounding_capabilities = 0;
    let source = Source::Window(program, args.to_vec(), access);
    let job = Session::new(source, false, fs.desktop_epoch());
    launch(
        "wayland",
        String::new(),
        &[],
        startup,
        None,
        Some(job),
        #[cfg(feature = "v8-runtime")]
        None,
    )
}

fn preparing(source: &Telegram, tcp: bool, seconds: u64) -> Result<(), &'static str> {
    let icon = icon(NAME).ok_or("missing registered icon")?;
    let mut view = NativeView::starting_application("Telegram Desktop", &icon)
        .ok_or("invalid launch resources")?;
    view.text("elapsed", alloc::format!("{:02}:{:02}", seconds / 60, seconds % 60));
    let percent = source.percent();
    view.text("checked", alloc::format!("{}", percent as u16 * 10));
    view.text("percent", alloc::format!("{percent}%"));
    port(|b| {
        b.mount(view);
        b.notifications = super::Outbox::new(Channel::Telegram);
        b.telegram_tcp = tcp.then(network::Grant::default);
        b.stage_icon(icon)
    })
    .filter(|v| *v)
    .ok_or("cannot open Telegram progress")?;
    log_line("linux: Telegram file check visible");
    Ok(())
}

fn show(source: &Source) -> Result<(), &'static str> {
    // Use the same versioned frame layout and validation as package views.
    let mut packet = Vec::from(*b"OV02\x02");
    let title;
    let caption = match source {
        Source::Reading(_) => return Err("unverified desktop package"),
        Source::Telegram(_) => "Telegram Desktop · Linux",
        #[cfg(feature = "test-demand-libraries")]
        Source::Libraries(_) => "Telegram Desktop · Linux",
        Source::Window(program, ..) => {
            // WindowProgram admits only an ASCII basename. The native
            // title field holds at most 96 UTF-8 bytes.
            let name = program.name()?;
            title = alloc::format!("{} · Wayland", &name[..name.len().min(84)]);
            &title
        }
    };
    for text in [
        caption,
        include_str!("../../../../orbita-linux-abi/ui/display.html"),
        include_str!("../../../../orbita-linux-abi/ui/display.css"),
    ] {
        packet.extend_from_slice(&(text.len() as u32).to_le_bytes());
        packet.extend_from_slice(text.as_bytes());
    }
    packet.push(0);
    let mut view = NativeView::parse(&packet).ok_or("invalid display resources")?;
    if !view.interactive_frame() || !view.accepts_frame() {
        return Err("missing interactive frame");
    }
    view.track_pointer_leave();
    port(|b| {
        b.mount(view);
        b.extended_input = true;
        b.window_commands.push_back(WindowCommand::EnableInput);
        b.window_commands.push_back(WindowCommand::EnableKeyboard);
        if source.prepared_telegram() {
            b.window_commands
                .push_back(WindowCommand::Decorations(Decorations::Client));
        }
    })
    .ok_or("cannot open Wayland window")?;
    if source.diagnostics() {
        log_line(if source.prepared_telegram() {
            "linux: Wayland client decorations negotiated"
        } else {
            "linux: Wayland desktop decorations negotiated"
        });
    }
    Ok(())
}

// A test launch may defer serial I/O, but it snapshots every counter and
// formats each record in the original turn, while this job owns BRIDGE.
#[derive(Default)]
struct Report {
    #[cfg(feature = "test-kit")]
    first: Option<crate::gui::telegram_log::FirstReport>,
}

impl Report {
    fn line(&mut self, args: core::fmt::Arguments<'_>) {
        #[cfg(feature = "test-kit")]
        if let Some(first) = &mut self.first {
            return first.line(args);
        }
        log_line_fmt(args);
    }

    fn record(&mut self, args: core::fmt::Arguments<'_>) {
        #[cfg(feature = "test-kit")]
        if let Some(first) = &mut self.first {
            return first.line(args);
        }
        orbita_platform::log_record_fmt(args);
    }
}

// A consumed admission cannot be reopened as a less restricted window.
enum Admission {
    Private,
    Folder(DesktopGrant),
    #[cfg(feature = "desktop-usb-files")]
    Tcp(Box<SourceTcp>),
    #[cfg(feature = "desktop-usb-tools")]
    ToolNetwork(&'static [(&'static str, [u8; 32])]),
    Started,
}

enum Source {
    Reading(delivery::Reading),
    Telegram(Telegram),
    #[cfg(feature = "test-demand-libraries")]
    Libraries(delivery::Counters),
    Window(file::Window, Vec<String>, Admission),
}

impl Source {
    fn diagnostics(&self) -> bool {
        #[cfg(all(feature = "desktop-source-window", not(feature = "test-source-window")))]
        if let Self::Window(window, ..) = self {
            return window.diagnostics();
        }
        true
    }

    fn prepared_telegram(&self) -> bool {
        match self {
            Self::Telegram(_) => true,
            #[cfg(feature = "test-demand-libraries")]
            Self::Libraries(_) => true,
            _ => false,
        }
    }
}

pub(super) struct Session {
    #[cfg(feature = "parallel-quantum")]
    pairs: desktop::pair::Stats,
    #[cfg(feature = "test-kit")]
    pub(super) launch: launch::Launch,
    #[cfg(feature = "test-owner-profile")]
    owner: desktop::OwnerTiming,
    source: Source,
    telegram_home: Option<DesktopGrant>,
    check: Option<check::Check>,
    tcp: bool,
    epoch: (usize, u64),
    app: Option<Box<ParkedDesktop>>,
    fresh: bool,
    wake: u64,
    progress: u8,
    #[cfg(feature = "desktop-tcp-progress")]
    pub(super) reading: orbita_ui::apps::native::ReadingProgress,
    seconds: u64,
    started: u64,
    #[cfg(feature = "desktop-usb-profile")]
    scan_started: Option<u64>,
    frames: u64,
    #[cfg(feature = "desktop-usb-outcome")]
    presented_owner: Option<u32>,
    #[cfg(feature = "desktop-usb-child-proof")]
    child_proof: child_proof::Probe,
    #[cfg(feature = "desktop-usb-key-proof")]
    key_proof: key_proof::Probe,
    #[cfg(feature = "test-kit")]
    last_surface: Option<(u32, u32)>,
    turns: u64,
    active_ms: u64,
    copy_ms: u64,
    presses: u64,
    #[cfg(feature = "desktop-input-work")]
    input_work: gesture_work::Meter,
    keys: u64,
    click_pending: bool,
    #[cfg(feature = "test-source-response")]
    response_reported: bool,
    last_report: u64,
}

// SAFETY: Session creates the private Store, display and every Rc reachable
// from Desktop inside its own methods. No handle or borrowed process object
// ever leaves it. Only Arc-owned snapshots, copied RGB and numeric messages
// cross the boundary. The queue is locked; this job is BSP-only from creation
// through teardown, and cannot be submitted to an AP or shared concurrently.
unsafe impl Send for Session {}

impl Session {
    fn new(source: Source, tcp: bool, epoch: (usize, u64)) -> Self {
        let check = match &source {
            Source::Telegram(profile) => check::Check::start(profile, 0, None),
            Source::Reading(_) | Source::Window(..) => None,
            #[cfg(feature = "test-demand-libraries")]
            Source::Libraries(_) => None,
        };
        Self {
            #[cfg(feature = "test-kit")]
            launch: launch::Launch::default(),
            #[cfg(feature = "test-owner-profile")]
            owner: desktop::OwnerTiming::default(),
            #[cfg(feature = "parallel-quantum")]
            pairs: desktop::pair::Stats::default(),
            source,
            telegram_home: None,
            check,
            tcp,
            epoch,
            app: None,
            fresh: true,
            wake: 0,
            progress: 0,
            #[cfg(feature = "desktop-tcp-progress")]
            reading: Default::default(),
            seconds: 0,
            started: monotonic_ms(),
            #[cfg(feature = "desktop-usb-profile")]
            scan_started: None,
            frames: 0,
            #[cfg(feature = "desktop-usb-outcome")]
            presented_owner: None,
            #[cfg(feature = "desktop-usb-child-proof")]
            child_proof: child_proof::Probe::default(),
            #[cfg(feature = "desktop-usb-key-proof")]
            key_proof: key_proof::Probe::default(),
            #[cfg(feature = "test-kit")]
            last_surface: None,
            turns: 0,
            active_ms: 0,
            copy_ms: 0,
            presses: 0,
            #[cfg(feature = "desktop-input-work")]
            input_work: Default::default(),
            keys: 0,
            click_pending: false,
            #[cfg(feature = "test-source-response")]
            response_reported: false,
            last_report: 0,
        }
    }

    fn telegram(&self) -> bool {
        !matches!(self.source, Source::Window(..))
    }

    pub(super) fn channel(&self) -> Channel {
        match self.source {
            #[cfg(feature = "test-demand-libraries")]
            Source::Libraries(_) => Channel::Telegram,
            Source::Reading(_) | Source::Telegram(_) => Channel::Telegram,
            Source::Window(..) => Channel::Linux,
        }
    }

    fn label(&self) -> &'static str {
        match self.source {
            #[cfg(feature = "test-demand-libraries")]
            Source::Libraries(_) => "Telegram",
            Source::Reading(_) | Source::Telegram(_) => "Telegram",
            Source::Window(..) => "Wayland",
        }
    }

    pub(super) fn ready(&self, now: u64) -> bool {
        now >= self.wake
    }

    #[cfg(feature = "test-kit")]
    pub(super) fn end_turn(&mut self) {
        // Exclude the mapping turn, including its initial context switch.
        if self.telegram() && self.app.is_some() && self.turns == 0 {
            self.launch.begin();
        } else {
            self.launch.returned();
        }
    }

    fn elapsed(&self) -> u64 {
        monotonic_ms().saturating_sub(self.started)
    }

    fn report(&mut self, phase: &str) {
        if !self.source.diagnostics() {
            return;
        }
        let Some(app) = &self.app else { return };
        let stats = app.statistics();
        let label = self.label();
        let elapsed = self.elapsed();
        let mut report = Report::default();
        #[cfg(feature = "test-demand-libraries")]
        if let Source::Libraries(counters) = &self.source {
            counters.report(phase, &mut report);
        }
        #[cfg(feature = "test-kit")]
        if phase == "first" && self.telegram() {
            report.first = Some(crate::gui::telegram_log::FirstReport::begin(
                crate::gui::now_s(), self.launch.intervals.take(),
            ));
        }
        report.line(format_args!(
            "linux: {label} {phase} elapsed_ms={} calls={} timers={} enosys={} clients={} protocol_errors={} frames={} releases={} notices={} last={}",
            elapsed,
            stats.syscalls,
            stats.timers,
            stats.unsupported,
            stats.clients,
            stats.protocol_errors,
            self.frames,
            self.presses,
            stats.notifications,
            stats.last_error.unwrap_or("none"),
        ));
        #[cfg(feature = "test-thread-stacks")]
        if phase == "first" && self.telegram() {
            report.line(format_args!(
                "linux: Telegram thread stacks first pending={}",
                app.pending_worker_pages()
            ));
        }
        #[cfg(feature = "test-page-gdtr")]
        if phase == "first" && self.telegram() {
            report.line(format_args!(
                "linux: Telegram page gdtr first owner={}",
                u8::from(desktop::gdtr_matches_bsp_owner())
            ));
        }
        #[cfg(feature = "parallel-quantum")]
        if phase == "first" && self.telegram() {
            report.line(format_args!(
                "linux: Telegram parallel first {}",
                desktop::pair::current_stats()
            ));
        }
        if cfg!(feature = "test-kit") && self.frames != 0 {
            report.line(format_args!(
                "linux: {label} frame costs {phase} turns={} active_ms={} copy_ms={} commits={} replaced={} reused={} bytes={} copied_bytes={} partial_commits={}",
                self.turns, self.active_ms, self.copy_ms,
                stats.commits, stats.replaced, stats.reused, stats.bytes,
                stats.copied_bytes, stats.partial_commits,
            ));
            if stats.peer_commits != 0 {
                report.record(format_args!(
                    "linux: {label} peer snapshots {phase} commits={}", stats.peer_commits,
                ));
            }
        }
        if cfg!(feature = "test-kit") && self.frames != 0 && matches!(phase, "first" | "stop") {
            let limit = orbita_linux_abi::runtime::wayland::WORKER_HANDOFF_LIMIT;
            if let Some(turns) = stats.batch_turns {
                report.record(format_args!(
                    "linux: {label} leader {phase} turns={} batches={} limit={limit} batch_turns={turns}",
                    stats.leader_turns, stats.batch_handoffs,
                ));
            } else {
                report.record(format_args!(
                    "linux: {label} leader {phase} turns={} batches={} limit={limit}",
                    stats.leader_turns, stats.batch_handoffs,
                ));
            }
        }
        #[cfg(feature = "test-sparse-tlb")]
        if matches!(phase, "first" | "stop")
            && let Some(tlb) = crate::scheduler::fresh_tlb()
        {
            report.line(format_args!("linux: {label} sparse tlb {phase} {tlb}"));
        }
        if cfg!(feature = "test-kit") && !self.telegram() && phase == "stop"
            && let Some(activity) = app.pointer_activity()
        {
            report.line(format_args!("linux: {label} pointer stop {activity}"));
        }
        if cfg!(feature = "test-kit") && !self.telegram()
            && let Some(activity) = app.policy_activity()
        {
            report.line(format_args!("linux: {label} policy {phase} {activity}"));
        }
        if cfg!(feature = "test-kit") && !self.telegram() && self.frames != 0
            && matches!(phase, "first" | "running")
            && let Some(tasks) = app.task_activity()
        {
            report.record(format_args!("linux: {label} tasks {phase} {tasks}"));
        }
        #[cfg(all(feature = "test-kit", feature = "desktop-breakpoint"))]
        if phase == "stop" && !self.telegram() && let Some(activity) = app.breakpoint_activity() {
            report.line(format_args!("linux: {label} breakpoints stop {activity}"));
            if let Some((origin, posts)) = app.breakpoint_origin() {
                report.record(format_args!(
                    "linux: {label} trap-origin stop {origin} self_posts={posts}"
                ));
            }
        }
        if cfg!(feature = "test-kit") && stats.child_faults > 0 {
            report.line(format_args!("linux: {label} child faults {phase} groups={}", stats.child_faults));
            if phase == "stop" && let Some(lookups) = app.child_lookups() {
                report.line(format_args!("linux: {label} first child fault lookups={lookups}"));
            }
        }
        if cfg!(feature = "test-kit") && stats.local > 0 {
            report.line(format_args!("linux: {label} local {phase} calls={}", stats.local));
        }
        if cfg!(feature = "test-kit") && self.keys != 0 {
            report.line(format_args!("linux: {label} keyboard {phase} strokes={}", self.keys));
        }
        if cfg!(feature = "test-kit") && self.tcp {
            network::report(phase, &mut report);
            let ip = stats.ip;
            report.line(format_args!(
                "linux: Telegram ip {phase} stream={} dgram={} netlink={} interface={} connect={} bind_errors={} option_errors={} open_errno={} connect_errno={}",
                ip.streams, ip.datagrams, ip.netlink, ip.interfaces, ip.connect,
                ip.bind_errors, ip.option_errors, ip.open_error, ip.connect_error,
            ));
            if phase == "stop" {
                for item in ip.rejected.into_iter().filter(|o| o.count > 0) {
                    let op = if item.setting { "set" } else { "get" };
                    report.line(format_args!(
                        "linux: Telegram {op}sockopt level={} name={} errno={} count={}",
                        item.level, item.name, item.errno, item.count
                    ));
                }
            }
        }
        #[cfg(all(feature = "command-pages", feature = "test-kit"))]
        if matches!(phase, "first" | "stop") && let Some(pages) = app.command_pages() {
            report.line(format_args!(
                "linux: Wayland pages {phase} images={} deferred={} populated={} reads={} fetches={}",
                pages.images, pages.deferred, pages.populated, pages.reads, pages.fetches
            ));
        }
        if cfg!(feature = "test-kit") && matches!(phase, "first" | "stop") {
            if self.telegram() {
                report.line(format_args!(
                    "linux: Telegram scheduled {phase} local={} top={:?}",
                    stats.local,
                    app.scheduled_calls(),
                ));
            }
            for (nr, count) in stats.missing {
                if count != 0 {
                    report.line(format_args!(
                        "linux: {label} {phase} missing nr={nr} calls={count}"
                    ));
                }
            }
        }
        #[cfg(all(feature = "test-fork-profile", feature = "desktop-private-fork", not(feature = "parallel-quantum")))]
        if matches!(phase, "first" | "stop") {
            if let Some([pages, uc, up, kc, kp]) = crate::scheduler::fork_activity() {
                report.line(format_args!(
                    "linux: {label} cow {phase} pages={pages} user_copy={uc} user_promote={up} kernel_copy={kc} kernel_promote={kp}"
                ));
            } else {
                report.line(format_args!("linux: {label} cow {phase} unavailable"));
            }
        }
        #[cfg(feature = "test-owner-profile")]
        if phase == "first" && self.owner.active() {
            report.line(format_args!("linux: {label} owner first {}", self.owner));
            // The owner timer is already stopped. Independently compare
            // the installed BSP table with CPUID at the accepted frame.
            #[cfg(feature = "test-source-owner-gdtr")]
            if !self.telegram() {
                report.line(format_args!(
                    "linux: Wayland page gdtr first owner={}",
                    u8::from(desktop::gdtr_matches_bsp_owner())
                ));
            }
        }
        #[cfg(feature = "test-kit")]
        if phase == "first"
            && let Some(profile) = self.app.as_mut().and_then(|app| app.finish_launch_profile())
        {
            #[cfg(feature = "test-fork-profile")]
            {
                let cow = cfg!(all(feature = "desktop-private-fork", not(feature = "parallel-quantum")));
                report.line(format_args!(
                    "linux: {label} fork memory first cow={} attempts={} completed={} us={} {}",
                    u8::from(cow), profile.fork_attempts, profile.forks,
                    profile.fork_us, profile.fork_pages(),
                ));
                let [leader, workers, children] = profile.charged;
                report.line(format_args!(
                    "linux: {label} entry ns first leader_user={} leader_system={} workers_user={} workers_system={} children_user={} children_system={}",
                    leader.user_ns, leader.system_ns, workers.user_ns,
                    workers.system_ns, children.user_ns, children.system_ns,
                ));
                // The packaged profile already publishes its timer samples.
                if !self.telegram() {
                    report.line(format_args!(
                        "linux: Wayland timer samples first client={} linker={} libc={} qt={} text={} wayland={} other={}",
                        profile.client, profile.linker, profile.libc, profile.qt,
                        profile.text, profile.wayland, profile.other,
                    ));
                }
            }
            if cfg!(any(feature = "test-owner-profile", feature = "test-fork-profile")) && !self.telegram() {
                #[cfg(feature = "test-source-slice")]
                {
                    let [eligible, issued, matched, handed, leader] = profile.repeat;
                    let pairs = profile.repeat_pairs;
                    let mode = u8::from(orbita_linux_abi::runtime::wayland::REPEAT_HANDOFF);
                    let phase = &profile.by_wayland[1];
                    report.line(format_args!(
                        "linux: Wayland scheduler first repeat={mode} eligible={eligible} issued={issued} matched={matched} handed={handed} leader={leader} pairs={pairs} configure_main_us={} configure_workers_us={} queued_us={} queued_full_us={} peer_us={}",
                        phase.role_us[0], phase.role_us[1], phase.worker_wait_us[0],
                        phase.queued_full_us, phase.main_with_ready_peer_us,
                    ));
                    let [timer, stopped, deferred, invalid, failed, blocked, other, pid_tid,
                        tid_pid, pid_time, time_pid, tid_time, time_tid, time_time, misc]
                        = profile.repeat_misses;
                    report.line(format_args!(
                        "linux: Wayland misses first timer={timer} stopped={stopped} deferred={deferred} invalid={invalid} failed={failed} blocked={blocked} other={other} pid_tid={pid_tid} tid_pid={tid_pid} pid_time={pid_time} time_pid={time_pid} tid_time={tid_time} time_tid={time_tid} time_time={time_time} misc={misc}"
                    ));
                }
                report.line(format_args!(
                    "linux: Wayland runtime us first enter={} dispatch={} service={} rotate_timer={} rotate_syscall={} parked={} forks={} max_anon_bytes={} top={:?}",
                    profile.enter, profile.dispatch, profile.service,
                    profile.rotate_timer, profile.rotate_syscall, profile.parked,
                    profile.forks, profile.max_anonymous_copy, profile.top,
                ));
            } else {
                self.launch.report(profile, &mut report);
            }
        }
        #[cfg(feature = "test-kit")]
        if let Some(first) = report.first {
            self.launch.first_report = first;
        }
    }

    /// The caller has installed this family's scheduler and CR3. Return
    /// None to park the job, or Some(status) after releasing all mappings.
    pub(super) fn run(
        &mut self, root: u64, fs: &mut MemoryVolume, cancelled: bool,
    ) -> Option<i64> {
        let Some(_slice) = desktop::Slice::start(root, self.fresh) else {
            if self.source.diagnostics() {
                log_line("linux: cannot bind private desktop root");
            }
            return Some(139);
        };
        let first = core::mem::replace(&mut self.fresh, false);
        #[cfg(feature = "test-kit")]
        self.launch.entered();
        #[cfg(feature = "parallel-quantum")]
        desktop::pair::resume_stats(self.pairs);
        // Revocation also covers the ticks spent opening a profile. Drop
        // the old execution state under its own root, before accepting input.
        let step = if cancelled || fs.desktop_epoch() != self.epoch {
            self.revoke()
        } else {
            self.step(first, fs)
        };
        #[cfg(feature = "parallel-quantum")]
        {
            self.pairs = desktop::pair::pause_stats();
        }
        match step {
            Ok(None) => None,
            result => {
                #[cfg(feature = "test-kit")]
                self.launch.first_report.flush(log_line);
                #[cfg(feature = "desktop-usb-outcome")]
                if !matches!(result, Ok(Some(0))) {
                    self.profile_failed(result.is_err());
                }
                #[cfg(feature = "desktop-usb-outcome")]
                self.profile_completed(result.is_err());
                #[cfg(feature = "desktop-usb-tcp-proof")]
                if self.tcp && matches!(self.source, Source::Window(..)) {
                    network::usb_closed();
                }
                self.report("stop");
                #[cfg(feature = "parallel-quantum")]
                if self.telegram() {
                    log_line_fmt(format_args!("linux: Telegram parallel stop {}", self.pairs));
                } else {
                    log_line_fmt(format_args!("linux: desktop pair {}", self.pairs));
                }
                if !matches!(result, Ok(Some(0))) && !self.telegram()
                    && let Some(app) = &self.app
                {
                    // run_slice has exchanged the job's own output vector.
                    // Never send client-controlled text to the serial log.
                    super::STDOUT.lock().extend(app.diagnostic());
                }
                self.app.take();
                match result {
                    Ok(code) => code,
                    Err(why) => {
                        if self.source.diagnostics() {
                            log_line_fmt(format_args!("linux: {} stopped: {why}", self.label()));
                        }
                        Some(139)
                    }
                }
            }
        }
    }

    fn install_telegram(&mut self, app: ParkedDesktop) -> Result<(), &'static str> {
        // The profile is trusted. Keep the same closeable window while
        // the client creates its own Wayland surface.
        let mark = icon(NAME).ok_or("missing registered icon")?;
        let mut view = NativeView::waiting_for_window("Telegram Desktop", &mark)
            .ok_or("invalid launch resources")?;
        self.seconds = self.elapsed() / 1000;
        view.text("elapsed", alloc::format!("{:02}:{:02}", self.seconds / 60, self.seconds % 60));
        port(|b| b.mount(view)).ok_or("Telegram window closed")?;
        log_line("linux: Telegram waiting for first window");
        #[cfg(feature = "test-stack-profile")]
        {
            let (committed, pending) = app.initial_stack_pages().ok_or("invalid initial stack")?;
            log_line_fmt(format_args!(
                "linux: Telegram initial stack committed={committed} pending={pending} guards=2",
            ));
        }
        self.app = Some(Box::new(app));
        #[cfg(feature = "test-kit")]
        if let Some(app) = &mut self.app {
            app.profile_launch(desktop::now_us);
        }
        log_line_fmt(format_args!(
            "linux: Telegram mapped private root sdk=0 network={} elapsed_ms={}",
            if self.tcp { "tcp" } else { "offline" },
            self.elapsed()
        ));
        Ok(())
    }

    fn revoke(&mut self) -> Result<Option<i64>, String> {
        // No client-controlled diagnostics may reach a later login.
        self.app.take();
        Ok(Some(125))
    }

    fn step(&mut self, first: bool, volume: &mut MemoryVolume) -> Result<Option<i64>, String> {
        if self.frames == 0 {
            // A close on the ordinary title bar must not reopen a window
            // when the first client buffer eventually arrives.
            if port(|_| ()).is_none() {
                if self.source.diagnostics() {
                    log_line_fmt(format_args!("linux: {} launch cancelled", self.label()));
                }
                return Ok(Some(0));
            }
            if first {
                match &self.source {
                    Source::Reading(read) => {
                        let fast_header = read.can_read_header();
                        let view = NativeView::reading_application("Telegram Desktop")
                            .ok_or("invalid launch resources")?;
                        port(|b| b.mount(view)).ok_or("cannot open Telegram read progress")?;
                        log_line("linux: Telegram progress visible");
                        // The dedicated disk has no USB session writer. Confirm
                        // its FAT chain and read only the table in this slice,
                        // before the compositor paints the initial transition.
                        if fast_header {
                            self.read_medium(true, volume)?;
                        }
                        return Ok(None);
                    }
                    Source::Telegram(profile) => {
                        preparing(profile, self.tcp, self.seconds)?;
                        log_line("linux: Telegram progress visible");
                        return Ok(None);
                    }
                    #[cfg(feature = "test-demand-libraries")]
                    Source::Libraries(_) => return Err("unexpected active desktop".into()),
                    #[cfg(feature = "desktop-usb-files")]
                    Source::Window(window, _, Admission::Tcp(check)) if check.percent() < 100 => {
                        let view = NativeView::reading_application(window.name()?)
                            .ok_or("cannot display file check")?;
                        port(|b| b.mount(view)).ok_or("window closed")?;
                        return Ok(None);
                    }
                    Source::Window(..) => {}
                }
            }
            let seconds = self.elapsed() / 1000;
            if self.telegram() && seconds != self.seconds {
                self.seconds = seconds;
                let label = alloc::format!("{:02}:{:02}", seconds / 60, seconds % 60);
                port(|b| b.labels.set("elapsed", &label));
            }
        }
        if self.app.is_none() {
            let source = match &mut self.source {
                Source::Reading(_) => {
                    self.read_medium(false, volume)?;
                    return Ok(None);
                }
                Source::Window(window, args, admission) => {
                    if !window.advance()? {
                        // Every slice rechecks cancellation and login identity.
                        // The selected directory is rebound only after admission.
                        return Ok(None);
                    }
                    #[cfg(feature = "desktop-usb-files")]
                    if let Admission::Tcp(check) = admission {
                        #[cfg(feature = "desktop-tcp-cache")]
                        check.release_under_pressure(crate::ALLOCATOR.stats().free_bytes);
                        #[cfg(feature = "desktop-usb-profile")]
                        self.scan_started.get_or_insert_with(crate::abi::foreign::source::micros);
                        #[cfg(feature = "desktop-tcp-burst")]
                        let done = check.advance_burst(crate::abi::foreign::source::micros)?;
                        #[cfg(not(feature = "desktop-tcp-burst"))]
                        let done = check.advance(crate::abi::foreign::source::micros)?;
                        let percent = check.percent();
                        let elapsed = monotonic_ms().saturating_sub(self.started);
                        let seconds = elapsed / 1000;
                        #[cfg(feature = "desktop-tcp-progress")]
                        let publish = self.reading.publish(elapsed, percent);
                        #[cfg(not(feature = "desktop-tcp-progress"))]
                        let publish = self.progress != percent || self.seconds != seconds;
                        if publish {
                            let value_changed = self.progress != percent;
                            let clock_changed = self.seconds != seconds;
                            self.progress = percent;
                            self.seconds = seconds;
                            port(|b| {
                                if value_changed || !cfg!(feature = "desktop-tcp-progress") {
                                    b.labels.set("loaded", &alloc::format!("{}", u16::from(percent) * 10));
                                    b.labels.set("percent", &alloc::format!("{percent}%"));
                                }
                                if clock_changed || !cfg!(feature = "desktop-tcp-progress") {
                                    b.labels.set("elapsed", &alloc::format!("{:02}:{:02}", seconds / 60, seconds % 60));
                                }
                            });
                        }
                        if !done { return Ok(None); }
                    }
                    let app = match core::mem::replace(admission, Admission::Started) {
                        Admission::Private => {
                            ParkedDesktop::isolated(window.open_private(args, volume)?)
                        }
                        Admission::Folder(grant) => match window.open_in(args, grant, volume) {
                            Ok(app) => app,
                            Err(WindowFailure::Revoked) => return self.revoke(),
                            Err(WindowFailure::Client(error)) => return Err(error),
                        },
                        #[cfg(feature = "desktop-usb-files")]
                        Admission::Tcp(check) => {
                            let file::Window::Source { pending, .. } = window else {
                                return Err("network launch requires an original file".into());
                            };
                            let launch = pending.take().ok_or("source window already started")?;
                            let app = launch.open_tcp(
                                volume, *check,
                                #[cfg(feature = "desktop-usb-profile")]
                                || {
                                    if let Some(start) = self.scan_started.take() {
                                        window.profile_checked(start);
                                    }
                                },
                            )?;
                            // No connection is possible before the digest, final catalog
                            // and login checks, and successful private root construction.
                            port(|b| b.telegram_tcp = Some(network::Grant::default()))
                                .ok_or("window closed")?;
                            self.tcp = true;
                            ParkedDesktop::isolated(app)
                        }
                        #[cfg(feature = "desktop-usb-tools")]
                        Admission::ToolNetwork(files) => {
                            let file::Window::Source { pending, .. } = window else {
                                return Err("network launch requires an original file".into());
                            };
                            #[cfg(feature = "desktop-usb-profile")]
                            let checking = crate::abi::foreign::source::micros();
                            let launch = pending.take().ok_or("source window already started")?;
                            let program = launch.admit(volume)?;
                            #[cfg(feature = "desktop-usb-profile")]
                            window.profile_checked(checking);
                            let profile = crate::hosts::fetch_dns(volume);
                            let app = ParkedDesktop::open_tool_with_network::<network::Network>(
                                program, volume, profile, files,
                            )?;
                            port(|b| b.telegram_tcp = Some(network::Grant::default()))
                                .ok_or("window closed")?;
                            self.tcp = true;
                            app
                        }
                        Admission::Started => return Err("window admission consumed".into()),
                    };
                    #[cfg(feature = "desktop-usb-profile")]
                    window.profile_mapped();
                    #[cfg(all(feature = "command-pages", feature = "test-kit"))]
                    if let Some(pages) = app.command_pages() {
                        log_line_fmt(format_args!(
                            "linux: Wayland pages mapped images={} deferred={} populated={} reads={} fetches={}",
                            pages.images, pages.deferred, pages.populated, pages.reads, pages.fetches
                        ));
                    }
                    self.app = Some(Box::new(app));
                    #[cfg(feature = "desktop-usb-work")]
                    if let Some(app) = &mut self.app {
                        window.start_work(app);
                    }
                    if window.diagnostics() {
                        #[cfg(any(feature = "test-owner-profile", feature = "test-fork-profile"))]
                        if let Some(app) = &mut self.app {
                            app.profile_launch(desktop::now_us);
                        }
                        log_line_fmt(format_args!(
                            "linux: Wayland mapped private root sdk=0 network={} name={} elapsed_ms={}",
                            if self.tcp { "tcp" } else { "offline" },
                            window.name()?, monotonic_ms().saturating_sub(self.started)
                        ));
                    }
                    return Ok(None);
                }
                #[cfg(feature = "test-demand-libraries")]
                Source::Libraries(_) => return Err("missing active desktop".into()),
                Source::Telegram(source) => source,
            };
            let began = monotonic_ms();
            // The source is shared by Arc. Only one version, bound to the
            // original boot medium, can be reused after a complete check.
            while !source.complete() {
                let percent = if let Some(check) = self.check.as_mut() {
                    let (worked, done) = check.poll()?;
                    if let Some(verified) = done {
                        *source = verified;
                    } else if !worked {
                        self.wake = monotonic_ms().saturating_add(1);
                        return Ok(None);
                    }
                    check.percent()
                } else {
                    source.check_block()?;
                    source.percent()
                };
                let progress = percent / 5;
                if progress > self.progress {
                    self.progress = progress;
                    let percent = progress * 5;
                    if percent.is_multiple_of(25) {
                        log_line_fmt(format_args!("linux: Telegram verified {percent}%"));
                    }
                    port(|b| {
                        b.labels
                            .set("checked", &alloc::format!("{}", percent as u16 * 10));
                        b.labels.set("percent", &alloc::format!("{percent}%"));
                    });
                }
                if monotonic_ms().saturating_sub(began) >= 16 {
                    return Ok(None);
                }
            }
            self.check = None;
            delivery::remember(source);
            let fs = source.mount()?;
            let (programs, libraries) = Telegram::inventory(&fs)?;
            if (programs, libraries) != (4, 384) {
                return Err("incomplete desktop image set".into());
            }
            log_line_fmt(format_args!(
                "linux: ORBIMG programs={programs} libraries={libraries} source_files=0"
            ));
            source
                .icon(&fs)
                .ok_or("invalid original Telegram icon")?;
            #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
            let pinned = source.pinned_rx(&fs).is_some_and(desktop::pin_primary);
            log_line_fmt(format_args!(
                "linux: verified profile=telegram files={} mount_ms={}",
                fs.files.len(),
                self.elapsed()
            ));
            let argv = [COMMAND.into()];
            let app = if let Some(folder) = self.telegram_home.take() {
                ParkedDesktop::telegram_in(fs, folder, volume)?
            } else if self.tcp {
                let connect = orbita_linux_abi::kernel::tcp::stack::connect::<network::Network>;
                ParkedDesktop::isolated(Desktop::open_with_tcp(fs, &argv, true, connect)?)
            } else {
                ParkedDesktop::isolated(Desktop::open(fs, &argv, true)?)
            };
            #[cfg(all(feature = "test-pinned-rx", not(feature = "parallel-quantum")))]
            if pinned {
                let bytes = desktop::seal_primary().ok_or("lost executable owner")?;
                log_line_fmt(format_args!("linux: Telegram pinned RX bytes={bytes}"));
            }
            self.install_telegram(app)?;
            return Ok(None);
        }
        let now = monotonic_ms();
        #[cfg(feature = "desktop-usb-key-proof")]
        let mut queued = None;
        #[cfg(feature = "desktop-usb-child-proof")]
        let mut proof_owner = None;
        let packet = BRIDGE
            .lock()
            .as_mut()
            .and_then(|b| {
                #[cfg(feature = "desktop-usb-key-proof")]
                {
                    queued = Some((b.owner, b.inbox.pending_actions()));
                }
                #[cfg(feature = "desktop-usb-child-proof")]
                {
                    proof_owner = Some(b.owner);
                }
                b.take_event(now)
            });
        let event = packet
            .and_then(CanvasInput::decode)
            .unwrap_or(CanvasInput::Frame(PointerInput::Idle));
        #[cfg(feature = "test-kit")]
        if let CanvasInput::Frame(PointerInput::Resize { width, height, maximized }) = &event {
            log_line_fmt(format_args!(
                "linux: Wayland requested {width}x{height} maximized={maximized}"
            ));
        }
        let app = self.app.as_mut().ok_or("missing application state")?;
        #[cfg(feature = "desktop-usb-key-proof")]
        if self.frames == 0 && let Some((pid, _)) = queued {
            self.source.profile_loading(pid, app);
        }
        #[cfg(feature = "desktop-usb-key-proof")]
        let first_key = self.key_proof.prepare(
            self.presented_owner, queued, self.frames,
            !matches!(event, CanvasInput::Frame(_)), || app.keyboard_target(),
        );
        let started = cfg!(feature = "test-kit").then(monotonic_ms);
        #[cfg(feature = "test-owner-profile")]
        let owner_turn = if self.frames == 0 && self.source.diagnostics() {
            self.owner.turn()
        } else {
            None
        };
        #[cfg(feature = "desktop-usb-profile")]
        let usb_turn = if self.frames == 0 { self.source.profile_begin() } else { None };
        #[cfg(feature = "desktop-local-profile")]
        let replies = usb_turn.and_then(|_| desktop::local_profile::Turn::begin());
        // Only already visible source programs. Never time keys, hover,
        // startup or a button from a different window.
        #[cfg(feature = "desktop-input-work")]
        if self.frames > 0 && self.presses < 2
            && matches!(event, CanvasInput::Frame(PointerInput::Release { .. }))
            && matches!(&self.source, Source::Window(file::Window::Source { .. }, ..))
        {
            if self.input_work.begin(self.presses + 1, input_micros) {
                app.profile_launch(input_micros);
            } else {
                let _ = app.finish_launch_profile();
            }
        }
        #[cfg(feature = "desktop-input-work")]
        let input_start = self.input_work.before(input_micros);
        let mut advance = || {
            if packet == Some(NativeView::POINTER_LEAVE) {
                app.advance_pointer_leave(volume, 12)
            } else {
                app.advance_canvas(volume, core::slice::from_ref(&event), 12)
            }
        };
        #[cfg(feature = "test-kit")]
        let step = self.launch.run(&mut advance);
        #[cfg(not(feature = "test-kit"))]
        let step = advance();
        #[cfg(feature = "desktop-usb-profile")]
        self.source.profile_turn(usb_turn);
        #[cfg(feature = "desktop-local-profile")]
        if usb_turn.is_some() {
            self.source.profile_local(replies.and_then(|turn| turn.finish()));
        }
        #[cfg(feature = "test-owner-profile")]
        drop(owner_turn);
        #[cfg(all(feature = "desktop-usb-widget", feature = "desktop-usb-child-proof"))]
        if let Some(pid) = self.presented_owner
            && pid != 0 && proof_owner == Some(pid)
            && let Some(verified) = app.take_widget_result()
        {
            orbita_platform::log_record_fmt(format_args!(
                "usb-widget: pid={pid} verified={}{}", u8::from(verified),
                if cfg!(feature = "desktop-usb-widget-map") {
                    " file_reads=1 file_maps=1"
                } else if cfg!(feature = "desktop-usb-widget-file") {
                    " file_reads=1"
                } else {
                    ""
                },
            ));
        }
        let step = match step {
            Ok(step) => step,
            Err(WindowFailure::Revoked) => return self.revoke(),
            Err(WindowFailure::Client(error)) => return Err(error),
        };
        #[cfg(feature = "desktop-input-work")]
        self.input_work.after(input_start, step.parked, input_micros);
        if let Some(started) = started {
            self.turns += 1;
            self.active_ms += monotonic_ms().saturating_sub(started);
        }
        #[cfg(feature = "desktop-usb-key-proof")]
        if let Some(first) = first_key {
            let receipt = first.finish(step.keys, step.parked, app.statistics().protocol_errors);
            orbita_platform::log_record_fmt(format_args!("{receipt}"));
        }
        #[cfg(feature = "desktop-usb-key-proof")]
        if let Some(progress) = self.key_proof.progress(
            self.presented_owner, queued, !matches!(event, CanvasInput::Frame(_)), step.keys,
        ) {
            let (previous, focused, committed) = app.preceding_key();
            orbita_platform::log_record_fmt(format_args!(
                "{progress} previous={previous} focused={} committed={}",
                u8::from(focused), u8::from(committed),
            ));
        }
        #[cfg(feature = "desktop-usb-key-proof")]
        if let Some(receipt) = self.key_proof.first_read(
            self.presented_owner, queued, || app.first_key_read(),
        ) {
            orbita_platform::log_record_fmt(format_args!("{receipt}"));
        }
        #[cfg(feature = "desktop-usb-child-proof")]
        if self.frames != 0 && self.presented_owner.is_some() {
            self.child_proof.record(
                self.presented_owner, proof_owner, now, app.child_exits(),
                |line| orbita_platform::log_record_fmt(line),
            );
            self.child_proof.fault(
                self.presented_owner, proof_owner, app.presented_child(),
                |line| orbita_platform::log_record_fmt(line),
            );
        }
        self.keys += step.keys as u64;
        // A full wait scan may back off. Charge elapsed work against that
        // delay and let Job::ready wake immediately on input or close.
        self.wake = if step.parked {
            now.saturating_add(2)
        } else {
            0
        };
        self.presses += step.releases as u64;
        self.click_pending |= step.releases != 0;
        if let Some(frame) = step.frame {
            let started = cfg!(feature = "test-kit").then(monotonic_ms);
            let (w, h) = frame.dimensions();
            #[cfg(feature = "test-kit")]
            if self.last_surface != Some((w, h)) {
                log_line_fmt(format_args!(
                    "linux: Wayland content {w}x{h} stride={} frame={}",
                    frame.stride(), self.frames + 1
                ));
                self.last_surface = Some((w, h));
            }
            let image = BitmapWallpaper::from_window_bgra(
                w,
                h,
                frame.stride(),
                frame.has_alpha(),
                frame.rows(),
            )
            .ok_or("invalid frame data")?;
            if let Some(started) = started {
                self.copy_ms += monotonic_ms().saturating_sub(started);
            }
            if self.frames == 0 {
                // Replace the launch scene and submit actual pixels together.
                // No empty client surface can be displayed in between.
                show(&self.source)?;
            }
            if port(|b| b.stage_frame(Arc::new(image))) == Some(true) {
                #[cfg(feature = "desktop-tcp-reopen")]
                if self.frames == 0 && self.tcp {
                    recent::accepted(step.read_blocks, self.epoch);
                }
                #[cfg(feature = "desktop-usb-profile")]
                if self.frames == 0 { self.source.profile_accepted(); }
                #[cfg(feature = "desktop-usb-work")]
                if self.frames == 0 && let Source::Window(window, ..) = &mut self.source {
                    window.stop_work(app);
                }
                #[cfg(feature = "desktop-usb-index-reads")]
                if self.frames == 0 && let Some(row) = app.finish_index_reads()
                    && let Some(owner) = port(|bridge| bridge.owner)
                {
                    orbita_platform::log_record_fmt(format_args!("usb-index: pid={owner} {row}"));
                }
                // Only an accepted snapshot can seed a later partial update.
                app.recycle(frame);
                self.frames += 1;
                if self.frames == 1 {
                    #[cfg(feature = "desktop-tcp-meter")]
                    if let Some(pid) = port(|bridge| bridge.owner) {
                        let [batches, bytes, read, digest] =
                            crate::boot::packages::desktop::PAGE_METER.drain();
                        orbita_platform::log_record_fmt(format_args!(
                            "usb-pages: pid={pid} batches={batches} bytes={bytes} read_us={read} digest_us={digest}"
                        ));
                        let [hit, stored, refused, pressure, expired] =
                            crate::boot::packages::desktop::PAGE_METER.drain_retained();
                        orbita_platform::log_record_fmt(format_args!(
                            "usb-held: pid={pid} hit={hit} stored={stored} refused={refused} pressure={pressure} expired={expired}"
                        ));
                    }
                    #[cfg(feature = "test-source-window")]
                    if let Source::Window(file::Window::Source { name: _name, .. }, ..) = &self.source {
                        // Accepted client pixels. Never a placeholder or the
                        // moment the job happened to enter the queue.
                        let accepted = crate::abi::foreign::source::micros();
                        orbita_platform::log_record_fmt(format_args!(
                            "source-window: frame_us={accepted}",
                        ));
                        #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
                        crate::boot::packages::desktop::report("first", accepted, _name);
                    }
                    #[cfg(feature = "test-kit")]
                    if self.source.prepared_telegram() {
                        crate::gui::between::SUBMISSION.accept(crate::gui::between::now_ns());
                    }
                    #[cfg(feature = "test-demand-window512")]
                    if matches!(&self.source, Source::Libraries(_)) && !app.finish_demand_window() {
                        return Err("failed to return launch buffers".into());
                    }
                    if self.source.diagnostics() {
                        log_line_fmt(format_args!(
                            "linux: Wayland view presented {w}x{h} elapsed_ms={}",
                            self.elapsed()
                        ));
                    }
                    #[cfg(feature = "test-kit")]
                    self.launch.first();
                    self.report("first");
                }
                if self.click_pending {
                    self.click_pending = false;
                    if self.source.diagnostics() {
                        log_line("linux: Wayland view updated after pointer input");
                    }
                }
                // Report only a drained gesture and an accepted snapshot of
                // its original surface. This is not a visual transition.
                #[cfg(feature = "desktop-usb-input")]
                if (1..=2).contains(&self.presses)
                    && matches!(&self.source, Source::Window(file::Window::Source { .. }, ..))
                    && let Some(app) = self.app.as_mut()
                {
                    let release = self.presses;
                    #[cfg(feature = "desktop-input-work")]
                    let mut measured = None;
                    app.consume_input_response(|sample| {
                        if let Some(pid) = port(|bridge| bridge.owner) {
                            #[cfg(feature = "desktop-input-work")]
                            { measured = Some(pid); }
                            orbita_platform::log_record_fmt(format_args!(
                                "usb-input: pid={pid} release={release} {sample}"
                            ));
                        }
                    });
                    #[cfg(feature = "desktop-input-work")]
                    if let Some(pid) = measured
                        && let Some(p) = app.finish_launch_profile()
                        && let Some(row) = self.input_work.finish(release)
                    {
                        let mut owners = [0u64; 3];
                        for stops in &p.entries {
                            for (owner, entry) in owners.iter_mut().zip(stops) {
                                *owner = owner.saturating_add(entry.zero_us)
                                    .saturating_add(entry.partial_us).saturating_add(entry.full_us);
                            }
                        }
                        orbita_platform::log_record_fmt(format_args!(
                            "usb-action: pid={pid} release={release} {row} enter_us={} dispatch_us={} service_us={} scheduler_us={} leader_us={} workers_us={} children_us={}",
                            p.enter, p.dispatch, p.service,
                            p.rotate_timer.saturating_add(p.rotate_syscall).saturating_add(p.parked),
                            owners[0], owners[1], owners[2]
                        ));
                    }
                }
                // The next submitted frame can precede socket consumption.
                // Wait independently for a live ticket on that exact surface.
                #[cfg(feature = "test-source-response")]
                if !self.response_reported && self.presses == 1
                    && matches!(&self.source, Source::Window(file::Window::Source { .. }, ..))
                    && self.source.diagnostics()
                    && let Some(app) = self.app.as_ref()
                    && let Some(response) = app.input_response()
                {
                    self.response_reported = true;
                    orbita_platform::log_record_fmt(format_args!("linux: Wayland response first {response}"));
                }
            }
        }
        port(|b| {
            for command in step
                .commands
                .into_iter()
                .chain(step.action.map(WindowCommand::Action))
            {
                #[cfg(feature = "test-kit")]
                if let WindowCommand::Limits(w, h, x, y) = &command {
                    log_line_fmt(format_args!(
                        "linux: Wayland limits min={w}x{h} max={x}x{y}"
                    ));
                }
                if command.encode().is_some() && b.window_commands.len() < 24 {
                    b.window_commands.push_back(command);
                }
            }
        });
        if cfg!(feature = "test-kit") && self.elapsed().saturating_sub(self.last_report) >= 20_000 {
            self.last_report = self.elapsed();
            self.report("running");
        }
        Ok(step.exit.map(i64::from))
    }
}
