//! Linux x86-64 execution. Local calls may return directly from the kernel.
//! Remaining user stops carry registers for the process-specific operations.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::{
    image::Image,
    memory::{Memory, PAGE, Result, up},
    stack,
    store::Store,
};
use crate::context::{self, Registers, Stop};
use alloc::collections::BTreeMap;
use crate::time::{Instant, SystemTime, UNIX_EPOCH};

// Keep the measurement boundaries next to the operations, with no clock
// reads or profiling state in normal firmware or in the SDK adapter.
macro_rules! launch_time {
    ($machine:expr, $part:ident $(($nr:expr))?, $body:expr) => {{
        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
        let started = $machine.launch.start();
        let value = $body;
        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
        if let Some(started) = started {
            $machine.launch.record(started, crate::runtime::launch::Part::$part $(($nr))?);
        }
        value
    }};
}

#[cfg(all(feature = "launch-profile", not(feature = "tools")))]
mod launch;
#[cfg(all(feature = "launch-profile", not(feature = "tools")))]
pub use launch::{EntryStats, LaunchProfile, LeaderTimers, WaylandStats};
#[cfg(all(feature = "launch-groups", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) use launch::groups::GroupProbe;
#[cfg(all(feature = "launch-groups", not(any(feature = "tools", target_os = "orbita"))))]
pub use launch::groups::GroupReport;
#[cfg(all(feature = "launch-touch", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) use launch::touch::Publication;
#[cfg(all(feature = "launch-touch", not(any(feature = "tools", target_os = "orbita"))))]
pub use launch::touch::Touch;
#[cfg(not(feature = "tools"))]
pub mod console;
mod capabilities;
#[cfg(test)]
mod clock_tests;
mod domain;
#[cfg(feature = "tools")]
pub mod driver;
mod events;
mod files;
mod ip;
mod locks;
#[cfg(test)]
mod memory_advice;
#[cfg(test)]
mod resize;
#[cfg(all(test, feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
mod primary_tests;
#[cfg(feature = "tools")]
pub mod notification_demo;
mod notifications;
mod metrics;
#[cfg(all(feature = "tools", any(test, target_os = "orbita")))]
mod outbound;
mod process;
#[cfg(all(feature = "source-reuse-stats", not(any(feature = "tools", target_os = "orbita"))))]
mod reuse;
#[cfg(all(test, not(feature = "tools")))]
mod remap;
#[cfg(any(feature = "tools", feature = "source-tool-network"))]
mod resolver;
#[cfg(not(feature = "tools"))]
mod seccomp;
mod signals;
mod sockets;
mod system;
#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
mod tail;
mod tasks;
mod unix;
mod userns;
#[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
pub mod v8;
pub mod wayland;
mod writeback;
use files::Descriptor;

const BREAK_SIZE: u64 = 64 << 20;
const MAX_IO: usize = 1 << 20;
const DESCRIPTOR_LIMIT: u64 = 256;

// CLI programs share the caller's overlay. A paused browser keeps a
// private, owned overlay across successive requests on the same thread.
enum Root<'a> {
    Borrowed(&'a mut Store),
    Owned(Box<Store>),
}
impl core::ops::Deref for Root<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(s) => s,
        }
    }
}
impl core::ops::DerefMut for Root<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(s) => s,
        }
    }
}

// Sparse user mappings belong to the calling Orbita process. Never let
// another engine overwrite a paused browser's mappings.
#[cfg(feature = "tools")]
struct Permit {
    _guard: spin::MutexGuard<'static, ()>,
}

#[cfg(feature = "tools")]
impl Permit {
    fn enter() -> core::result::Result<Self, String> {
        static ACTIVE: spin::Mutex<()> = spin::Mutex::new(());
        let guard = ACTIVE.try_lock().ok_or("another program owns this address space")?;
        Ok(Self { _guard: guard })
    }
}

const EXECUTION_TIMEOUT: &str = "process execution deadline exceeded";

struct Machine<'a> {
    fs: Root<'a>,
    // An exclusive borrow for the foreground command. No machine owns
    // a pointer to the desktop across a background scheduling boundary.
    desktop_files: Option<orbita_fs::DesktopFiles<'a>>,
    #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
    resource_access: Option<crate::store::desktop::file::resources::Access<'a>>,
    #[cfg(feature = "tools")]
    driver: Option<driver::Bridge>,
    domain: domain::Namespace,
    display: Option<Box<wayland::Display>>,
    notices: Option<Box<notifications::Bus>>,
    metrics: Option<Box<metrics::Counters>>,
    #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
    launch: launch::Monitor,
    ip: ip::Policy,
    #[cfg(not(feature = "tools"))]
    dial: Option<crate::kernel::tcp::Connect>,
    #[cfg(all(feature = "source-tool-network", not(feature = "tools")))]
    resolver: Option<alloc::rc::Rc<resolver::Service>>,
    #[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
    script: Option<Box<v8::Channel>>,
    vm: Memory,
    fds: BTreeMap<i32, Descriptor>,
    locks: locks::Registry,
    output: Vec<u8>,
    #[cfg(not(feature = "tools"))]
    capture: Option<console::Capture>,
    cwd: String,
    brk_min: u64,
    brk_max: u64,
    brk: u64,
    start: Instant,
    clock_origin: Option<u64>,
    expires: Option<Instant>,
    slice_deadline: Option<Instant>,
    // The next entry must select saved registers from the queue. A slice
    // can end before we have checked whether a thread is runnable.
    scheduler_parked: bool,
    // Set only after a full, unsuccessful scan during this resume call.
    // This belongs to the whole machine, including all fork branches.
    #[cfg(not(feature = "tools"))]
    waiting_for_events: bool,
    trace: bool,
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    tail: tail::Tail,
    exit: Option<i32>,
    family: process::Family,
    #[cfg(all(feature = "source-reuse-stats", not(any(feature = "tools", target_os = "orbita"))))]
    reuse: reuse::Report,
    tasks: tasks::Tasks,
    #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
    parallel: tasks::Parallel,
    local: signals::Local,
    // The execution domain is shared by the entire process family.
    avx: bool,
    dispositions: [signals::Action; 64],
    events: events::Events,
    changes: events::inotify::Registry,
    tid: u64,
    clear_tid: u64,
    limits: [(u64, u64); 16],
}
impl<'a> Machine<'a> {
    #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
    fn primary_fault(&mut self, address: u64, error: u64) -> crate::kernel::PrimaryFault {
        use crate::kernel::PrimaryFault;
        let started = self.start_system();
        #[cfg(feature = "stack-pages")]
        if let Some(result) = self.vm.stack_fault(address, error) {
            self.finish_system(started, result == PrimaryFault::Resolved);
            return result;
        }
        // Classify a user violation before touching the device. No failed
        // resolution can be reinterpreted as a recoverable child exit.
        if self.vm.primary_denied(address, error) {
            self.finish_system(started, false);
            return PrimaryFault::Denied;
        }
        #[cfg(feature = "launch-touch")]
        { self.vm.arrival = None; }
        #[cfg(feature = "demand-reuse")]
        let ok = {
            // The desktop opt-in must not change the fault path of an
            // unselected executable or a helper inheriting the same Store.
            #[cfg(feature = "source-reuse")]
            let eligible = self.fs.pending.selected.as_ref()
                .is_some_and(|selected| selected.owns_mapping(&self.vm));
            #[cfg(not(feature = "source-reuse"))]
            let eligible = true;
            if eligible {
                self.vm.fault_primary_from(address, error, self.family.parked_memory())
            } else {
                self.vm.fault_primary(address, error)
            }
        };
        #[cfg(not(feature = "demand-reuse"))]
        let ok = self.vm.fault_primary(address, error);
        #[cfg(feature = "launch-touch")]
        if ok && let Some(arrival) = self.vm.arrival.take() && self.family.pid() == 1 {
            self.launch.touch_fault(arrival, error == 20);
        }
        #[cfg(feature = "source-reuse-stats")]
        if ok && let Some((rights, pages, shared)) = self.vm.take_publication() {
            self.reuse.published(self.family.pid(), rights, pages, shared);
        }
        self.finish_system(started, ok);
        if ok { PrimaryFault::Resolved } else { PrimaryFault::Failed }
    }

    fn new(fs: &'a mut Store, trace: bool) -> Self {
        Self::with_root(Root::Borrowed(fs), trace)
    }

    fn with_root(fs: Root<'a>, trace: bool) -> Self {
        let start = Instant::now();
        #[cfg(target_os = "uefi")]
        let (start, origin_ms) = start.process_origin();
        Self {
            fs,
            desktop_files: None,
            #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
            resource_access: None,
            #[cfg(feature = "tools")]
            driver: None,
            domain: domain::Namespace::default(),
            display: None,
            notices: None,
            metrics: None,
            #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
            launch: launch::Monitor::default(),
            #[cfg(feature = "tools")]
            ip: ip::Policy::Online,
            #[cfg(not(feature = "tools"))]
            ip: ip::Policy::Offline,
            #[cfg(not(feature = "tools"))]
            dial: None,
            #[cfg(all(feature = "source-tool-network", not(feature = "tools")))]
            resolver: None,
            #[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
            script: None,
            output: Vec::new(),
            #[cfg(not(feature = "tools"))]
            capture: None,
            vm: Memory::default(),
            locks: locks::Registry::default(),
            fds: (0..=2)
                .map(|n| (n, Descriptor::new("/dev/tty".into(), 0, u64::from(n != 0))))
                .collect(),
            cwd: "/home".into(),
            brk_min: 0,
            brk_max: 0,
            brk: 0,
            start,
            #[cfg(target_os = "orbita")]
            clock_origin: Some(orbita_sdk::sys::time::now_ms()),
            #[cfg(target_os = "uefi")]
            clock_origin: Some(origin_ms),
            #[cfg(not(any(target_os = "orbita", target_os = "uefi")))]
            clock_origin: None,
            expires: None,
            slice_deadline: None,
            scheduler_parked: false,
            #[cfg(not(feature = "tools"))]
            waiting_for_events: false,
            trace,
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            tail: tail::Tail::default(),
            exit: None,
            family: process::Family::default(),
            #[cfg(all(feature = "source-reuse-stats", not(any(feature = "tools", target_os = "orbita"))))]
            reuse: reuse::Report::default(),
            tasks: tasks::Tasks::default(),
            #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
            parallel: tasks::Parallel::default(),
            local: signals::Local::default(),
            avx: orbita_abi::context::avx_enabled(),
            dispositions: [signals::Action::default(); 64],
            events: events::Events::default(),
            changes: events::inotify::Registry::default(),
            tid: 1,
            clear_tid: 0,
            limits: core::array::from_fn(|i| match i {
                3 => (stack::SIZE, stack::SIZE),
                4 => (0, 0),
                6 => (128, 128),
                7 => (DESCRIPTOR_LIMIT, DESCRIPTOR_LIMIT),
                8 => (0, 0),
                _ => (u64::MAX, u64::MAX),
            }),
        }
    }

    fn load(&mut self, args: &[String], env: &[String]) -> core::result::Result<Registers, String> {
        let path = args.first().ok_or("missing command")?;
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        if self.fs.pending.primary.is_some() {
            self.fs.primary_plan(path).map_err(|_| "invalid primary owner")?
                .ok_or("invalid primary identity")?;
            return self.load_path(path, args, env, None);
        }
        let (path, args) = process::scripts::resolve(self, path, args, env)
            .map_err(|e| format!("cannot open {path} or its script interpreter errno={e}"))?;
        if let Some(name) = self.fs.command(&path) {
            let plan = self.native(name, &args, env, 0)
                .map_err(|e| format!("Orbita sh: {path} errno={e}"))?;
            return match plan {
                files::native::Launch::Exit(code) => {
                    self.exit = Some(code);
                    Ok(Registers::default())
                }
                files::native::Launch::Image(path, args, vars) => self.load_path(&path, &args, &vars, None),
            };
        }
        self.load_path(&path, &args, env, None)
    }

    fn load_path(
        &mut self,
        path: &str,
        args: &[String],
        env: &[String],
        previous: Option<&Memory>,
    ) -> core::result::Result<Registers, String> {
        self.local
            .set_name(path.rsplit('/').next().unwrap_or(path).as_bytes());
        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(main) = self.fs.primary_plan(path).map_err(|_| "invalid primary owner")? {
            let exe = main.image.load_deferred(&main, &mut self.vm)?;
            return self.start_loaded(path, args, env, main.image.interpreter.as_deref(), exe);
        }
        let file = self
            .fs
            .code_file(path, false)
            .map_err(|e| format!("cannot open {path} errno={e}"))?;
        let image = Image::from_file(&file).map_err(|e| format!("{path}: {e}"))?;
        #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
        if let Some(monitor) = &self.fs.command_pages
            && let Some(exe) = image.page_command(&file, &mut self.vm, monitor)? {
            return self.start_loaded(path, args, env, image.interpreter.as_deref(), exe);
        }
        // During exec, the previous image is still parked for rollback.
        // Its unmodified pages are eligible even without a living parent.
        let sources = previous.into_iter().chain(self.family.parked_memory());
        let (exe, reused) = image.load_program(&file, &mut self.vm, sources)?;
        if self.trace && reused != 0 {
            println!("elf: private image reused_bytes={reused}");
        }
        self.start_loaded(path, args, env, image.interpreter.as_deref(), exe)
    }

    fn start_loaded(
        &mut self,
        path: &str,
        args: &[String],
        env: &[String],
        interpreter: Option<&str>,
        exe: crate::image::Loaded,
    ) -> core::result::Result<Registers, String> {
        self.brk_min = exe.end;
        self.brk = exe.end;
        self.brk_max = (exe.end + BREAK_SIZE).min(if exe.base == 0 {
            context::FIXED_END
        } else {
            context::HIGH
        });
        self.vm
            .map(exe.end, self.brk_max - exe.end, 0)
            .map_err(|_| "brk reservation")?;
        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
        let mut ld_end = 0;
        let (ld, rip) = if let Some(name) = interpreter {
            let loader = self
                .fs
                .code_file(name, true)
                .map_err(|_| format!("interpreter {name} missing"))?;
            let interpreter = Image::from_file(&loader)?;
            if interpreter.interpreter.is_some() {
                return Err("nested interpreter".into());
            }
            let loaded = interpreter.load(&loader, &mut self.vm)?;
            #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
            {
                ld_end = loaded.end;
            }
            (loaded.base, loaded.entry)
        } else {
            (0, exe.entry)
        };
        #[cfg(all(feature = "demand-stack", not(any(feature = "tools", target_os = "orbita"))))]
        let deferred = !cfg!(feature = "parallel-quantum")
            // An owned display also runs on a private root with the ordinary
            // fully verified reader. The stopped kernel still admits the root.
            && (self.fs.command_pages.is_some() || self.vm.has_primary()
                || (matches!(self.fs, Root::Owned(_)) && self.display.is_some()))
            && context::can_defer_stack();
        #[cfg(not(all(feature = "demand-stack", not(any(feature = "tools", target_os = "orbita")))))]
        let deferred = false;
        let (rsp, aux) = stack::prepare(
            &mut self.vm, &exe, ld, args, env, self.family.userns().ids(), deferred,
        )
            .map_err(|e| format!("stack setup errno={e}"))?;
        self.fs
            .links
            .insert("/proc/self/exe".into(), path.to_owned());
        self.fs.insert("/proc/self/auxv", aux);
        let mut cmdline = args.join("\0").into_bytes();
        cmdline.push(0);
        self.fs.insert("/proc/self/cmdline", cmdline);
        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
        if self.family.pid() == 1 {
            self.launch.loaded(exe.base..exe.end, ld..ld_end);
        }
        if self.trace {
            println!(
                "elf: {path} base={:#x} ld={ld:#x} rip={rip:#x} sp={rsp:#x}",
                exe.base
            )
        }
        Ok(Registers {
            rip,
            rsp,
            ..Default::default()
        })
    }
    fn set_break(&mut self, target: u64) -> u64 {
        if !(self.brk_min..=self.brk_max).contains(&target) {
            return self.brk;
        }
        let old = up(self.brk).unwrap();
        let new = up(target).unwrap();
        let r = if new > old {
            self.vm.protect(old, new - old, 3)
        } else if new < old {
            self.vm
                .release(new, old - new)
                .and_then(|_| self.vm.map(new, old - new, 0).map(|_| ()))
        } else {
            Ok(())
        };
        if r.is_ok() {
            self.brk = target
        }
        self.brk
    }

    fn mmap(&mut self, [hint, size, rights, flags, fd, offset]: [u64; 6]) -> Result<u64> {
        let len = up(size).filter(|&n| n > 0).ok_or(22)?;
        if rights > 7 || flags & 3 == 0 || offset % PAGE != 0 {
            return Err(22);
        }
        // Reject unsupported permissions before a fixed mapping can
        // write back or release any part of the old address range.
        #[cfg(not(feature = "tools"))]
        if rights & 6 == 6 {
            return Err(13);
        }
        #[cfg(all(feature = "source-widget-map", not(any(feature = "tools", target_os = "orbita"))))]
        let widget = if flags & 32 == 0
            && let Some(resources) = &self.fs.resources
            && let Some(desc) = self.fds.get(&(fd as i32))
            && desc.desktop_file().is_none() && !self.is_memfd(fd as i32)
            && resources.is_widget(&desc.current_path())
        {
            self.check_mapping_access(fd as i32)?;
            resources.widget_mapping(&self.fs, offset, len, rights)?
        } else {
            None
        };
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        let source = self.demand_mapping(fd as i32, offset, len, rights, flags, hint)?;
        #[cfg(not(all(feature = "demand-libraries", not(feature = "tools"))))]
        let source: Option<(crate::store::Bytes, u64)> = None;
        let fragment = source.is_some();
        // A temporary fragment starts at zero, a retained input at its
        // original byte. Shared aliases always compare file offsets.
        let shared_offset = offset;
        let (source, offset) = match source {
            Some((data, start)) => (Some(data), start),
            None => (None, offset),
        };
        let mut blocks = if !fragment && flags & 32 == 0 {
            self.block_file(fd as i32)
        } else {
            None
        };
        let mut file = if fragment {
            source
        } else if blocks.is_some() {
            self.check_mapping_access(fd as i32)?;
            None
        } else if flags & 32 == 0 {
            Some(self.mapping_data(fd as i32)?)
        } else {
            None
        };
        let user_file = file.is_some() && self.fds.get(&(fd as i32))
            .is_some_and(|d| d.desktop_file().is_some());
        if user_file && flags & 3 != 2 {
            // Shared dirty mappings require live writeback to OrbitaFS.
            return Err(19);
        }
        let backed = file.is_some() || blocks.is_some();
        let noexec = blocks.is_some() || file.is_some() && (user_file || self.is_memfd(fd as i32));
        #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
        let noexec = noexec || file.is_some() && self.fds.get(&(fd as i32))
            .is_some_and(|d| self.fs.data_file(d.current_path().as_ref()));
        #[cfg(all(feature = "source-widget-map", not(any(feature = "tools", target_os = "orbita"))))]
        let noexec = noexec || widget.is_some();
        if noexec && rights & 4 != 0 {
            return Err(1);
        }
        let shared = if flags & 3 == 2 {
            None
        } else if backed {
            shared_offset.checked_add(len).ok_or(22)?;
            Some(self.shared_inode(fd as i32, rights)?)
        } else {
            Some((0, true))
        };
        // Keep shared read-only file pages distinct from shared native
        // image pages in this family, including aliases in parked roots.
        // No guest pathname can name this internal, read-only backing.
        #[cfg(all(feature = "source-widget-map", not(any(feature = "tools", target_os = "orbita"))))]
        let shared = if widget.is_some() && shared.is_some() {
            Some((self.locks.inode("\0widget-map"), false))
        } else {
            shared
        };
        // Only MAP_PRIVATE | MAP_ANONYMOUS can participate in lazy
        // discard, wipe-on-fork and private remapping as zero-filled pages.
        let anonymous = !backed && flags & 3 == 2;
        let prot = rights as u32;
        #[cfg(not(feature = "tools"))]
        let private_file = file.is_some() && shared.is_none() && !noexec && flags & 0x100000 == 0;
        let initial = if backed || shared.is_some() { 3 } else { prot };
        // Reserve only the virtual interval for a regular private file.
        // A low fixed command overlay, a parked root, shared mappings and
        // sealed descriptors retain the original installation path.
        #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
        let initial = if private_file
            && matches!(prot, 1 | 3 | 5)
            && (hint == 0 || hint >= context::MAP_BASE)
            && self.vm.slot() == 0
        {
            0
        } else {
            initial
        };
        let at = if flags & (0x10 | 0x100000) != 0 {
            if flags & 0x100000 == 0 {
                // Success requires one fully covering private area of
                // this same immutable version. No shared page exists in
                // that interval, so writebacks() would have no entries.
                #[cfg(not(feature = "tools"))]
                if private_file && !fragment && size == len
                    && let Some(data) = &file
                    && self.vm.remap_file(hint, len, prot, data, offset)?
                {
                    #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(any(feature = "tools", target_os = "orbita"))))]
                    if prot == 5 && let Some(resources) = &self.fs.resources {
                        resources.addon_rx(data, offset, size);
                    }
                    return Ok(hint);
                }
                // A fixed mapping may replace another offset of this very
                // file. Reacquire its bytes after flushing the old pages.
                // An authenticated fragment has no writable aliases. Its
                // original owner must be promoted before any shared map.
                let reload = !fragment && file.take().is_some();
                let reload_blocks = blocks.take().is_some();
                self.writeback(hint, len, true)?;
                if reload_blocks {
                    blocks = Some(self.block_file(fd as i32).ok_or(9)?);
                }
                if reload {
                    file = Some(self.mapping_data(fd as i32)?);
                }
                self.vm.release(hint, len)?;
            }
            self.vm.map_as(hint, len, initial, anonymous)?
        } else if hint != 0
            && let Ok(at) = self.vm.map_as(hint, len, initial, anonymous)
        {
            at
        } else {
            self.vm.allocate_as(len, PAGE, initial, anonymous)?
        };
        if let Some(data) = blocks {
            if let Err(error) = data.read(offset as usize, len as usize, |delta, part| {
                self.vm.write(at + delta as u64, part)
            }) {
                self.vm.release(at, len)?;
                return Err(error);
            }
        } else if let Some(data) = &file {
            let bytes = data.get(offset as usize..).unwrap_or_default();
            let bytes = &bytes[..bytes.len().min(len as usize)];
            let install = match initial {
                #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
                0 => self.vm.commit_image(at, len, prot, bytes),
                _ if bytes.is_empty() => Ok(()),
                _ => self.vm.write(at, bytes),
            };
            #[cfg(all(feature = "source-widget-map", not(any(feature = "tools", target_os = "orbita"))))]
            let install = install.and_then(|()| match &widget {
                Some(plan) => plan.overlay(|delta, part| self.vm.write(at + delta as u64, part)),
                None => Ok(()),
            });
            if let Err(error) = install {
                self.vm.release(at, len)?;
                return Err(error);
            }
        }
        if initial != 0 && initial != prot && let Err(error) = self.vm.protect(at, len, prot) {
            self.vm.release(at, len)?;
            return Err(error);
        }
        if noexec && let Err(error) = self.vm.noexec(at, len) {
            self.vm.release(at, len)?;
            return Err(error);
        }
        if let Some((inode, writable)) = shared
            && let Err(error) = self.vm.share_with(
                at,
                len,
                inode,
                shared_offset,
                writable,
                self.family.parked_memory(),
            )
        {
            self.vm.release(at, len)?;
            return Err(error);
        }
        #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(any(feature = "tools", target_os = "orbita"))))]
        if prot == 5 && let (Some(resources), Some(data)) = (&self.fs.resources, &file) {
            resources.addon_rx(data, offset, size);
        }
        #[cfg(not(feature = "tools"))]
        if private_file
            && !fragment
            && matches!(prot, 1 | 5)
            && let Some(data) = file
        {
            self.vm.remember_file(at, size, &data, offset);
        }
        #[cfg(all(feature = "worker-pages", not(any(feature = "tools", target_os = "orbita"))))]
        if hint == 0 && rights == 0 && flags == 0x20022 && offset == 0
            && !cfg!(feature = "parallel-quantum") && self.display.is_some()
            && matches!(self.fs, Root::Owned(_)) && context::can_defer_stack()
        {
            // MAP_PRIVATE | MAP_ANONYMOUS | MAP_STACK. No fixed mappings,
            // files, shared memory, prefault requests or executable stacks.
            self.vm.note_thread_stack(at, len);
        }
        Ok(at)
    }

    fn clock(&mut self, clock: u64, addr: u64, usecs: bool) -> Result<u64> {
        let t = match clock {
            0 | 5 => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| 5)?,
            #[cfg(not(feature = "tools"))]
            2 | 3 => self.cpu_duration(clock == 3),
            #[cfg(feature = "tools")]
            2 | 3 => self.start.elapsed(),
            1 | 4 | 6 | 7 => self.start.elapsed(),
            _ => return Err(22),
        };
        let fraction = match (clock, usecs) {
            (_, true) => t.subsec_micros(),
            (5 | 6, _) => t.subsec_millis() * 1_000_000,
            _ => t.subsec_nanos(),
        };
        // Validate the complete result, including a possible second page.
        let mut fields = [0; 16];
        fields[..8].copy_from_slice(&t.as_secs().to_le_bytes());
        fields[8..].copy_from_slice(&u64::from(fraction).to_le_bytes());
        self.vm.write(addr, &fields)?;
        Ok(0)
    }
    fn utsname(&mut self, addr: u64) -> Result<u64> {
        let mut buf = [0; 390];
        for (i, word) in [
            "Linux",
            "orbita",
            "6.1.0-orbita",
            "#1 Orbita user ABI",
            "x86_64",
            "(none)",
        ]
        .iter()
        .enumerate()
        {
            buf[i * 65..i * 65 + word.len()].copy_from_slice(word.as_bytes());
        }
        self.vm.write(addr, &buf)?;
        Ok(0)
    }
    fn limit(&mut self, which: u64, set: u64, get: u64) -> Result<u64> {
        let limit = self.limits.get_mut(which as usize).ok_or(22)?;
        if get != 0 {
            self.vm.put(get, limit.0)?;
            self.vm.put(get + 8, limit.1)?;
        }
        if set != 0 {
            let soft = self.vm.word(set)?;
            let hard = self.vm.word(set + 8)?;
            if soft > hard {
                return Err(22);
            }
            if hard > limit.1 {
                return Err(1);
            }
            *limit = (soft, hard);
        }
        Ok(0)
    }
    // Direct unit-test calls use the same policy check, without scheduler
    // side effects. Both hardware entry points go through dispatch.
    #[cfg(test)]
    fn syscall(&mut self, r: &mut Registers, args: [u64; 6]) -> Result<u64> {
        #[cfg(not(feature = "tools"))]
        self.check_filter(r, &args)?;
        self.allowed_call(r, args)
    }

    fn allowed_call(&mut self, r: &mut Registers, args: [u64; 6]) -> Result<u64> {
        #[cfg(any(feature = "v8-worker", all(feature = "tools", test)))]
        if let Some(channel) = &mut self.script
            && let core::ops::ControlFlow::Break(result) = channel.intercept(&mut self.vm, r.rax, args)
        {
            return result;
        }
        let [a, b, c, d, _, _] = args;
        match r.rax {
            #[cfg(not(feature = "tools"))]
            157 if matches!(a as u32, 21 | 22) => self.seccomp(r.rax, args),
            #[cfg(not(feature = "tools"))]
            317 => self.seccomp(r.rax, args),
            9 => {
                let result = self.mmap(args);
                #[cfg(all(feature = "source-widget", feature = "source-child-proof",
                          not(any(feature = "tools", target_os = "orbita"))))]
                if d & 32 == 0
                    && let Some(resources) = &self.fs.resources
                    && let Some(desc) = self.fds.get(&(args[4] as i32))
                    && desc.desktop_file().is_none()
                {
                    resources.record_widget_map(&desc.path, self.family.pid() == 1, args, result.err());
                }
                result
            }
            // Linux accepts an aligned empty range. No page or file is
            // touched. Bad flags and W+X still enter the normal checks.
            10 if b == 0 && a % PAGE == 0 && c <= 5 => Ok(0),
            10 => {
                if c <= 7 && c & 2 == 0 {
                    self.writeback(a, b, false)?;
                }
                let prot = c.try_into().map_err(|_| 22)?;
                let change = self.vm.protect(a, b, prot);
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                if change == Err(13) {
                    self.tail.protection = self.vm.protection_denial(a, b, prot);
                }
                change?;
                Ok(0)
            }
            11 => {
                self.writeback(a, b, true)?;
                self.vm.release(a, b)?;
                Ok(0)
            }
            12 => Ok(self.set_break(a)),
            13..=15 | 62 | 127 | 128 | 131 | 157 | 200 | 234 | 297 => self.signal_call(r, args),
            24 => {
                self.yield_thread();
                Ok(0)
            }
            25 => self.vm.mremap(a, b, c, d),
            26 => self.msync(a, b, c),
            27 => self.vm.mincore(a, b, c),
            35 => self.nanosleep(a, false, false),
            230 if a <= 1 && b <= 1 => self.nanosleep(c, b != 0, a == 0),
            // Namespace creation is restricted to a private fork.
            // spawn_process checks ownership for a nested PID namespace.
            56 if a & userns::NAMESPACES != 0 && !process::pids::namespace_clone(a) => Err(22),
            // Linux clone(2) shares parent_tid with the process descriptor.
            // Thread pidfds and passing both outputs aren't supported here.
            56 if a & 0x1000 != 0 && a & (0x10000 | 0x100000) != 0 => Err(22),
            56 if a & 0x10000 == 0 => self.fork_process(r, args),
            56 => self.thread(r, args),
            57 => self.fork_process(r, [17, 0, 0, 0, 0, 0]),
            58 => self.fork_process(r, [0x4111, 0, 0, 0, 0, 0]),
            59 => self.execve(r, a, b, c),
            61 => self.wait4(args),
            247 => self.waitid(args),
            434 => self.pidfd_open(a, b),
            435 => self.clone3(r, a, b),
            #[cfg(not(feature = "tools"))]
            309 => self.getcpu(a, b),
            334 => self.rseq(a, b as u32 as u64, c as u32 as u64, d as u32),
            60 => {
                self.exit_thread((a & 255) as i32);
                #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                if self.exit.is_some() {
                    self.family.primary_exit(60);
                }
                Ok(0)
            }
            202 => self.futex(args),
            272 => self.unshare(a),
            273 => self.set_robust_list(a, b),
            274 => self.get_robust_list(a as i32, b, c),
            28 => {
                let result = self.vm.advise(a, b, c as u32);
                #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                          not(any(feature = "tools", target_os = "orbita"))))]
                if result == Err(22) && self.family.pid() == 1 && self.fs.pending.origin.is_some() {
                    self.tail.advice.reject(&self.vm, a, b, c as u32);
                }
                result
            }
            // Orbita does not allocate x86 protection keys or enable PKRU.
            // The raw syscall checks both argument words before reporting
            // exhaustion. Bits 0 and 1 disable access and writes, respectively.
            330 if a != 0 || b & !3 != 0 => Err(22),
            330 => Err(28),
            39 => Ok(self.family.local_pid()),
            231 => {
                self.exit = Some((a & 255) as i32);
                #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                self.family.primary_exit(231);
                Ok(0)
            }
            63 => self.utsname(a),
            96 => self.clock(0, a, true),
            97 => self.limit(a, 0, b),
            #[cfg(not(feature = "tools"))]
            98 => self.getrusage(a, b),
            99 => self.sysinfo(a),
            160 => self.limit(a, b, 0),
            302 if a == 0 || a == self.family.local_pid() => self.limit(b, c, d),
            125 | 126 => self.capabilities(r.rax == 126, a, b),
            140 | 141 | 143 | 145 | 204 => self.scheduling(r.rax, args),
            102 | 104..=108 | 115..=120 => self.credentials(r.rax, args),
            110 => Ok(self.family.local_parent()),
            109 | 111 | 112 | 121 | 124 => self.family.groups(r.rax, a, b),
            158 => match a {
                0x1002 if b == 0 || (context::MAP_BASE..context::HIGH).contains(&b) => {
                    r.fs_base = b;
                    Ok(0)
                }
                0x1003 => {
                    self.vm.put(b, r.fs_base)?;
                    Ok(0)
                }
                _ => Err(22),
            },
            186 => Ok(self.tid),
            201 => {
                let t = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| 5)?
                    .as_secs();
                if a != 0 {
                    self.vm.put(a, t)?
                }
                Ok(t)
            }
            218 => {
                self.clear_tid = a;
                Ok(self.tid)
            }
            228 => self.clock(a, b, false),
            229 if a <= 7 => {
                if b != 0 {
                    self.vm.put(b, 0)?;
                    self.vm
                        .put(b + 8, if matches!(a, 5 | 6) { 1_000_000 } else { 1 })?
                }
                Ok(0)
            }
            46 | 47 => self.message(a as i32, b, c, r.rax == 46),
            307 => self.send_many(a as i32, b, c as u32, d),
            41..=45 | 48..=55 | 288 => self.network(r.rax, args),
            7 | 22 | 213 | 232 | 233 | 253..=255 | 271 | 281 | 283 | 284 | 286 | 287 | 290 | 291 | 293 | 294 | 441 => {
                self.event_syscall(r.rax, args)
            }
            318 => {
                let mut bytes = vec![0; b.min(65536) as usize];
                crate::entropy(&mut bytes).map_err(|_| 5)?;
                self.vm.write(a, &bytes)?;
                Ok(bytes.len() as u64)
            }
            _ => self.files(r.rax, args),
        }
    }

    #[cfg(any(test, feature = "tools"))]
    fn run(&mut self, mut regs: Registers) -> core::result::Result<i32, String> {
        if let Some(status) = self.exit {
            self.flush(true);
            return Ok(status);
        }
        self.resume(&mut regs)?
            .ok_or("unexpected process suspension".into())
    }

    fn linux_labels(&self) -> Option<context::Linux> {
        self.linux_labels_for(self.tid)
    }

    fn linux_labels_for(&self, tid: u64) -> Option<context::Linux> {
        // Never install a local-reply budget for a filtered thread. In a
        // two-CPU entry the worker may be in the queue, not self.local.
        #[cfg(not(feature = "tools"))]
        {
            let filtered = if self.tid == tid {
                self.local.filters.active()
            } else {
                !self.tasks.allows_local_replies(tid)
            };
            if filtered {
                return None;
            }
        }
        // The in-place ABI answers UID/GID calls using the initial IDs.
        // Re-evaluate on every entry, including after a process switch.
        self.clock_origin
            .filter(|_| self.family.userns().initial() && !self.trace
                && (!cfg!(feature = "tools") || self.metrics.is_none()))
            .and_then(|start| context::Linux::new(self.family.local_pid(), tid, start))
    }

    fn service_local_sockets(&mut self) {
        launch_time!(self, Service, {
            self.service_display();
            if let Some(bus) = &mut self.notices {
                bus.pump();
            }
        });
    }

    // The scheduler owns all stopped calls, including the second call
    // captured in a shared quantum. None leaves the original registers
    // intact for the selected I/O retry. No queue selection happens here.
    fn dispatch(&mut self, regs: &mut Registers, args: [u64; 6]) -> Option<Result<u64>> {
        let n = regs.rax;
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        if let Some(capture) = &mut self.capture {
            capture.begin_call();
        }
        let services = self.display.is_some() || self.notices.is_some();
        let waiting = services && matches!(n, 7 | 232 | 271 | 281 | 441);
        // A service turn is separate from the caller's system CPU time.
        // On an unfiltered wait start charging only after the service turn.
        #[cfg(not(feature = "tools"))]
        let mut system_start = (!waiting || self.local.filters.active()).then(|| self.start_system());
        #[cfg(not(feature = "tools"))]
        if let Err(errno) = self.check_filter(regs, &args) {
            #[cfg(feature = "syscall-tail")]
            if n == 10 && errno == 13 {
                self.tail.protection = Some(crate::memory::ProtectionDenial::Filter);
            }
            if let Some(start) = system_start {
                self.finish_system(start, false);
            }
            return Some(Err(errno));
        }
        // A previous send can exceed one bounded display turn. Produce
        // available replies before taking the readiness snapshot, including
        // on a zero-time probe. A denied call never reaches the services.
        if waiting {
            #[cfg(not(feature = "tools"))]
            if let Some(start) = system_start.take() {
                self.finish_system(start, false);
            }
            self.service_local_sockets();
        }
        #[cfg(not(feature = "tools"))]
        let system_start = system_start.unwrap_or_else(|| self.start_system());
        // Observe only calls admitted by seccomp. Permissions must be
        // sampled before a successful transition replaces the old ones.
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        let prior = (n == 10 && matches!(args[2], 3 | 5 | 6 | 7))
            .then(|| self.vm.policy_range(args[0], args[1]));
        #[cfg(all(feature = "source-origin", feature = "source-outcome",
                  not(any(feature = "tools", target_os = "orbita"))))]
        if matches!(n, 2 | 4 | 6 | 21 | 83 | 88 | 89 | 257 | 258 | 262 | 266 | 267 | 269 | 332 | 439)
            && self.family.pid() == 1 && self.fs.pending.origin.is_some()
        {
            self.tail.origin.begin(n);
        }
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        if self.tail.origin.opened_archive() {
            self.tail.forks.begin(n, self.family.pid() == 1, self.preparing_image());
        }
        let result = launch_time!(self, Dispatch(n), self.allowed_call(regs, args));
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        if self.tail.origin.opened_archive() {
            self.tail.forks.complete(n, &args, result.err(), self.tail.origin.opened_build_info());
        }
        #[cfg(all(feature = "source-origin", feature = "source-outcome",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.origin.complete(result.err());
        #[cfg(all(feature = "source-outcome", feature = "source-tools", not(feature = "tools")))]
        self.family.record_tool_io(n, &args, result.err(), &self.vm);
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        if matches!(n, 9 | 10 | 157 | 444..=446) {
            self.record_policy(n, args, prior, result);
        }
        #[cfg(not(feature = "tools"))]
        self.finish_system(system_start, false);
        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
        if matches!(n, 9 | 10 | 11 | 25) && let Ok(value) = result {
            self.launch.mapping(self.family.pid(), n, args, value, &self.fds);
        }
        if result == Err(38) && let Some(stats) = &mut self.metrics {
            stats.unimplemented(n);
            #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
            if stats.unsupported == 1 {
                // Only admitted calls counted here. A filtered errno 38
                // must not displace the first unsupported ABI operation.
                let phase = self.outcome_phase();
                self.tail.first_missing(n, self.family.pid() == 1, self.tid == self.family.local_pid(), phase);
            }
        }
        if services && matches!(n, 0 | 1 | 3 | 19 | 20 | 42..=48 | 299 | 307) {
            self.service_local_sockets();
        }
        if result == Err(11) && self.defer_local_io(n, args) {
            if let Some(stats) = &mut self.metrics {
                stats.deferred += 1;
            }
            return None;
        }
        Some(result)
    }

    fn should_pause(&self) -> bool {
        #[cfg(feature = "tools")]
        if self.driver.as_ref().is_some_and(driver::Bridge::completed) {
            return true;
        }
        self.slice_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
    }

    fn resume(&mut self, regs: &mut Registers) -> core::result::Result<Option<i32>, String> {
        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
        self.begin_parallel(context::pair_available)?;
        let mut previous = None;
        let mut repeats = 0u64;
        // A new turn may have delivered input, I/O or a timeout. Keep the
        // saved-register guard until poll_runnable selects a live thread.
        #[cfg(not(feature = "tools"))]
        {
            self.waiting_for_events = false;
            // Never carry a candidate across a return to the desktop.
            #[cfg(feature = "batch-turn")]
            self.tasks.cancel_batch_turn();
            #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))]
            self.tasks.cancel_repeat();
        }
        #[cfg(not(feature = "tools"))]
        let mut remaining = 4096u32;
        loop {
            #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
            if self.fs.pending.failed() {
                return Err("Telegram media verification failed".into());
            }
            #[cfg(not(feature = "tools"))]
            {
                if remaining == 0 {
                    return Ok(None);
                }
                remaining -= 1;
            }
            if self.should_pause() {
                return Ok(None);
            }
            if self.expires.is_some_and(|limit| Instant::now() >= limit) {
                return Err(EXECUTION_TIMEOUT.into());
            }
            // Dispatch, socket service and thread rotation have completed.
            // Never interrupt a syscall or split a single display pump.
            #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
            if self.frame_ready() {
                return Ok(None);
            }
            if self.scheduler_parked {
                // rotate() already scanned the entire family before
                // parking. Do not repeat that scan in the same turn.
                #[cfg(not(feature = "tools"))]
                if self.waiting_for_events {
                    return Ok(None);
                }
                launch_time!(self, Parked, self.poll_runnable(regs))?;
                #[cfg(not(feature = "tools"))]
                if self.scheduler_parked {
                    return Ok(None);
                }
                continue;
            }
            // A retry resumes an earlier blocking call. It has no reply batch.
            #[cfg(not(feature = "tools"))]
            let mut local_replies = crate::kernel::LocalReplies::default();
            #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
            let mut repeat = None;
            if !self.tasks.take_io_retry() {
                #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
                if self.local.ready_signals() != 0 {
                    self.tasks.cancel_batch_turn();
                }
                #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
                if self.local.ready_signals() != 0 {
                    self.tasks.cancel_repeat();
                }
                self.deliver(regs)
                    .map_err(|e| format!("invalid signal frame errno={e}"))?;
                if let Some(code) = self.exit {
                    self.flush(true);
                    if self.family.pid() == 1 {
                        return Ok(Some(code));
                    }
                    launch_time!(self, RotateSyscall, self.rotate(regs, false))?;
                    continue;
                }
                #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
                if remaining != 0 && self.run_pair(regs)? {
                    remaining -= 1;
                    if let Some(code) = self.exit {
                        // Only the primary process is eligible for a pair.
                        self.flush(true);
                        return Ok(Some(code));
                    }
                    continue;
                }
                // A fresh label set per thread and per quantum. A full
                // trace must see every trap. Only the kernel service can
                // report the number of completed in-place replies.
                #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
                self.vm.prepare_primary_pc(regs.rip).map_err(|_| "primary entry unavailable")?;
                let local = self.linux_labels();
                // Force a real trap through the ordinary dispatcher for
                // exactly one entry. Do not change labels or reply counts.
                #[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
                let local = {
                    repeat = self.take_repeat(local.is_some());
                    if repeat.is_some() { None } else { local }
                };
                #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
                let start_pc = regs.rip;
                // SAFETY: only approved programs in our private sparse area.
                // No Rust borrows of guest buffers remain live across entry.
                let reason = launch_time!(self, Enter, unsafe {
                    match local {
                        #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
                        _ if let Some(span) = self.vm.fault_ranges() => {
                            context::enter_primary(regs, local, span, &mut |addr, error| {
                                self.primary_fault(addr, error)
                            })
                        }
                        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
                        _ if self.parallel.enabled() => {
                            context::enter_on(regs, local, self.local.cpu)
                        }
                        Some(labels) => context::enter_linux(regs, labels),
                        None => context::enter(regs),
                    }
                });
                #[cfg(not(feature = "tools"))]
                let reason = reason.map(|(stop, completed, cpu)| {
                    #[cfg(feature = "source-outcome")]
                    if stop == Stop::UserFault {
                        // The kill trampoline has no resumable registers.
                        // Record this owner before a faulted child is reaped.
                        let phase = self.outcome_phase();
                        let pid = self.family.pid();
                        let writer = self.capture.as_ref()
                            .map_or([0; 4], |c| c.failure_codes(pid, self.tid));
                        self.tail.first_fault(
                            pid == 1, self.tid == self.family.local_pid(), phase, completed.fault, writer,
                        );
                    }
                    #[cfg(feature = "fork-profile")]
                    self.launch.charge(self.family.pid(), self.tid, cpu);
                    self.family.charge_cpu(&mut self.local, cpu);
                    local_replies = completed;
                    let completed = crate::kernel::LocalCalls::count(completed);
                    #[cfg(feature = "launch-profile")]
                    if matches!(stop, Stop::Timer | Stop::Syscall) {
                        self.launch.entry(
                            self.family.pid(), self.tid, stop, completed, (start_pc, regs.rip), &self.tasks,
                        );
                    }
                    if completed != 0 && let Some(stats) = &mut self.metrics {
                        stats.calls += u64::from(completed);
                        stats.local += u64::from(completed);
                    }
                    stop
                });
                #[cfg(all(feature = "repeat-profile", not(feature = "tools")))]
                if repeat.is_some() {
                    self.launch.repeat_stop(reason);
                }
                match reason {
                    Some(Stop::Timer) => {
                        if let Some(stats) = &mut self.metrics {
                            stats.timers += 1;
                        }
                        #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
                        self.launch.timer(self.family.pid(), regs.rip);
                        launch_time!(self, RotateTimer, self.rotate(regs, true))?;
                        continue;
                    }
                    Some(Stop::Syscall) => {
                        if let Some(stats) = &mut self.metrics {
                            stats.trap(regs.rax);
                        }
                    }
                    #[cfg(not(feature = "tools"))]
                    Some(Stop::Breakpoint) => {
                        self.breakpoint(regs);
                        if let Some(code) = self.exit {
                            self.flush(true);
                            if self.family.pid() == 1 {
                                return Ok(Some(code));
                            }
                            launch_time!(self, RotateSyscall, self.rotate(regs, false))?;
                        }
                        continue;
                    }
                    #[cfg(not(feature = "tools"))]
                    Some(Stop::UserFault) if self.retire_faulted_child(regs)? => continue,
                    // Invalid entries, a lost root and primary-process faults
                    // still stop the invocation, with the usual diagnostics.
                    _ => {
                        #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
                        {
                            self.tail.terminal = match reason {
                                Some(Stop::UserFault) if self.family.pid() == 1 =>
                                    if self.tid == self.family.local_pid() { 2 } else { 3 },
                                _ => 4,
                            };
                        }
                        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                        return Err(self.resume_failure(matches!(reason, Some(Stop::UserFault))));
                        #[cfg(any(not(feature = "syscall-tail"), feature = "tools"))]
                        return Err(format!(
                            "cannot resume ip={:#x} sp={:#x} fs={:#x}",
                            regs.rip, regs.rsp, regs.fs_base
                        ));
                    }
                }
            }
            let args = [regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9];
            let n = regs.rax;
            let Some(result) = self.dispatch(regs, args) else {
                #[cfg(all(feature = "repeat-profile", not(feature = "tools")))]
                if repeat.is_some() {
                    self.launch.missed(launch::Miss::Deferred);
                }
                launch_time!(self, RotateSyscall, self.rotate(regs, false))?;
                continue;
            };
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            self.record_completion(n, &args, result);
            if self.trace && !matches!(n, 72 | 13 | 14 | 3 | 228 | 39 | 186) {
                let key = (n, args, self.tid, result);
                if previous != Some(key) {
                    previous = Some(key);
                    repeats = 0;
                }
                repeats = repeats.saturating_add(1);
                // A busy timer or a userspace spin loop must not monopolize
                // the serial console. Report repeated calls at powers of two.
                if repeats.is_power_of_two() {
                    let name = String::from_utf8_lossy(&self.local.name);
                    println!(
                        "elf: syscall {n} {args:x?} -> {result:x?} tid={} {:?} x{repeats}",
                        self.tid,
                        name.trim_end_matches('\0')
                    );
                }
                if repeats == 128 {
                    self.tasks.trace_waiters();
                }
            }
            if let Some(code) = self.exit {
                #[cfg(all(feature = "repeat-profile", not(feature = "tools")))]
                if repeat.is_some() {
                    self.launch.missed(launch::Miss::Stopped);
                }
                self.flush(true);
                if self.family.pid() == 1 {
                    return Ok(Some(code));
                }
                launch_time!(self, RotateSyscall, self.rotate(regs, false))?;
                continue;
            }
            regs.rax = result.unwrap_or_else(|errno| (-i64::from(errno)) as u64);
            #[cfg(not(feature = "tools"))]
            launch_time!(self, RotateSyscall, self.after_entry(
                regs, local_replies, n, result.is_ok(),
                #[cfg(any(feature = "repeat-profile", feature = "worker-budget"))] repeat,
            ))?;
            #[cfg(feature = "tools")]
            launch_time!(self, RotateSyscall, self.rotate(regs, false))?;
        }
    }
}
fn environment(fs: &mut Store) -> Vec<String> {
    fs.mkdir_all("/run/user/1000");
    system::install(fs);
    #[cfg(feature = "tools")]
    if fs.file("/etc/resolv.conf").is_err() {
        fs.insert("/etc/resolv.conf", resolver::CONFIG.to_vec());
    }
    let mut env = vec![
        "HOME=/home",
        "USER=orbita",
        "PATH=/usr/bin:/bin",
        "TERM=dumb",
        "LANG=C",
        "TMPDIR=/tmp",
        "TZ=UTC",
        "XDG_RUNTIME_DIR=/run/user/1000",
    ];
    // Mesa's surfaceless platform can render in user space with no DRM node.
    // Avoid launching a software rasterizer worker for every host CPU.
    if fs
        .files
        .contains_key("/usr/share/glvnd/egl_vendor.d/50_mesa.json")
    {
        env.extend([
            "LIBGL_ALWAYS_SOFTWARE=1",
            "EGL_PLATFORM=surfaceless",
            "GALLIUM_DRIVER=softpipe",
            "LP_NUM_THREADS=1",
            "MESA_SHADER_CACHE_DISABLE=true",
        ]);
    }
    // Servo ships a closed set of checked GStreamer plugins. Scanning them
    // in the same process avoids cloning the entire graphics address space
    // and blocking the first media features behind a scanner pipe.
    if fs.files.contains_key("/servo/servoshell") {
        env.push("GST_REGISTRY_FORK=no");
        if fs
            .files
            .contains_key("/usr/lib/orbita/gstreamer-1.0/libgstapp.so")
        {
            env.extend([
                "GST_PLUGIN_SYSTEM_PATH_1_0=/usr/lib/orbita/gstreamer-1.0",
                "GST_PLUGIN_PATH_1_0=",
                // ORC's JIT publishes instructions through simultaneous
                // RW and RX aliases. The ELF overlay currently maps copies.
                // Use the plugins' upstream C implementations until guest
                // file-backed aliases share the same physical pages.
                "ORC_CODE=backup",
            ]);
        }
    }
    let env = env.into_iter().map(String::from).collect();
    #[cfg(feature = "tools")]
    let env = {
        let mut env = env;
        crate::toolchain::environment(fs, &mut env);
        env
    };
    env
}

#[cfg(feature = "tools")]
/// Run one command tree to completion with the default network policy.
pub fn run(fs: &mut Store, args: &[String], trace: bool) -> core::result::Result<i32, String> {
    run_until(fs, args, trace, None)
}

#[cfg(feature = "tools")]
/// Run a command tree with an optional monotonic deadline.
pub fn run_until(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    expires: Option<Instant>,
) -> core::result::Result<i32, String> {
    execute(fs, args, trace, expires, ip::Policy::Online, None)
}

#[cfg(feature = "tools")]
/// Disable IP sockets for the entire ELF family, including after exec.
/// This is a diagnostic policy for the syscall adapter, not a sandbox.
pub fn run_offline(
    fs: &mut Store,
    args: &[String],
    trace: bool,
) -> core::result::Result<i32, String> {
    execute(fs, args, trace, None, ip::Policy::Offline, None)
}

#[cfg(feature = "tools")]
/// Run a boot-time Chromium check with either no IP sockets or just one
/// fixed TCP destination. An exec or a redirect cannot change the policy.
pub fn run_chromium_fixture(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    http: bool,
) -> core::result::Result<i32, String> {
    let policy = if http {
        ip::Policy::ChromiumFixture
    } else {
        ip::Policy::Offline
    };
    let limit = Instant::now() + crate::time::Duration::from_secs(180);
    execute(fs, args, trace, Some(limit), policy, None)
}

#[cfg(feature = "tools")]
/// Run a local compiler test with fd 1 pointing at a fresh overlay file.
/// Keep stderr separate so diagnostics cannot satisfy a stdout expectation.
pub fn run_test(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    stdout: &str,
) -> core::result::Result<i32, String> {
    let limit = Instant::now() + crate::time::Duration::from_secs(30);
    execute(fs, args, trace, Some(limit), ip::Policy::Offline, Some(stdout))
}

#[cfg(feature = "tools")]
fn execute(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    expires: Option<Instant>,
    ip: ip::Policy,
    stdout: Option<&str>,
) -> core::result::Result<i32, String> {
    let _permit = Permit::enter()?;
    let mut env = environment(fs);
    if ip == ip::Policy::Offline {
        env.push("CARGO_NET_OFFLINE=true".into());
    }
    let args = crate::toolchain::direct(fs, args);
    let mut vm = Machine::new(fs, trace);
    vm.ip = ip;
    if let Some(path) = stdout {
        vm.fs.links.remove(path);
        vm.fs.insert(path, Vec::new());
        let mut output = Descriptor::new(path.to_string(), 0, 1);
        output.lock = Some(vm.locks.open(path));
        vm.fds.insert(1, output);
    }
    vm.expires = expires;
    // Even the upstream -quit path initializes its Qt platform plugin.
    // Interactive applications are launched by wayland::window instead.
    if args.first().is_some_and(|v| v == "/Telegram/Telegram") && args.iter().any(|v| v == "-quit") {
        vm.start_display(&mut env)?;
    }
    let r = vm.load(&args, &env)?;
    let result = vm.run(r);
    vm.locks.collect(&mut vm.fs, true);
    result
}

#[cfg(test)]
mod environment_tests {
    use super::*;

    #[test]
    fn only_a_servo_media_overlay_selects_the_checked_plugins_and_portable_orc_code() {
        let mut fs = Store::new();
        fs.insert("/usr/lib/orbita/gstreamer-1.0/libgstapp.so", vec![7]);
        assert!(
            !environment(&mut fs)
                .iter()
                .any(|v| v.starts_with("GST_") || v.starts_with("ORC_"))
        );
        fs.insert("/servo/servoshell", vec![1]);
        let values = environment(&mut fs);
        for expected in [
            "GST_REGISTRY_FORK=no",
            "GST_PLUGIN_SYSTEM_PATH_1_0=/usr/lib/orbita/gstreamer-1.0",
            "GST_PLUGIN_PATH_1_0=",
            "ORC_CODE=backup",
        ] {
            assert!(values.iter().any(|item| item == expected));
        }
        fs.files
            .remove("/usr/lib/orbita/gstreamer-1.0/libgstapp.so");
        let values = environment(&mut fs);
        assert!(values.iter().any(|v| v == "GST_REGISTRY_FORK=no"));
        assert!(
            !values
                .iter()
                .any(|v| v.starts_with("GST_PLUGIN") || v.starts_with("ORC_"))
        );
    }

    #[test]
    fn software_egl_is_selected_only_for_an_overlay_with_mesa() {
        let mut fs = Store::new();
        assert!(
            !environment(&mut fs)
                .iter()
                .any(|v| v.starts_with("GALLIUM_DRIVER="))
        );
        assert!(fs.dirs.contains("/run/user/1000"));
        fs.insert("/usr/share/glvnd/egl_vendor.d/50_mesa.json", vec![]);
        let env = environment(&mut fs);
        assert!(env.iter().any(|s| s == "EGL_PLATFORM=surfaceless"));
        assert!(env.iter().any(|s| s == "LIBGL_ALWAYS_SOFTWARE=1"));
    }
}
