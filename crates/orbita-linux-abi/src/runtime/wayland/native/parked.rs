//! A scheduled window can outlive one exclusive borrow of the login's home.
//! A directory grant never becomes a stored reference to the live volume.
use super::*;
use orbita_fs::{DesktopFiles, DesktopGrant, MemoryVolume};
#[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
use crate::store::desktop::file::resources::Access as ResourceAccess;

/// A rejected directory grant is terminal and distinct from a client fault.
/// Do not publish the previous owner's diagnostics after revocation.
#[derive(Debug)]
pub enum WindowFailure {
    /// Login, folder identity or traversal permission changed.
    Revoked,
    /// An ordinary error of the command or its display.
    Client(String),
}

/// A private display or a command with an explicitly granted directory.
/// The mutable process is visible only inside a bounded, authenticated turn.
pub struct ParkedDesktop {
    app: Option<Desktop<'static>>,
    access: Access,
}

enum Access {
    Isolated,
    Folder(DesktopGrant),
    Revoked,
}

impl<'a> Desktop<'a> {
    // Only the command constructor below can enter this path. Explicitly
    // rebuild both lifetime-bearing fields. The remaining parts (including
    // VM, descriptors and fork branches) move without cloning or allocation.
    #[inline]
    fn with_home<'b>(self, home: Option<DesktopFiles<'b>>) -> Desktop<'b> {
        let Root::Owned(owner) = self.machine.fs else {
            unreachable!("a scheduled folder requires an owned command tree")
        };
        let machine = Machine {
            fs: Root::Owned(owner),
            desktop_files: home,
            #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
            resource_access: None,
            ..self.machine
        };
        Desktop { machine, ..self }
    }
}

impl ParkedDesktop {
    /// Preserve an existing private display, including the closed Telegram
    /// profile. This constructor neither selects a folder nor grants a UID.
    pub fn isolated(app: Desktop<'static>) -> Self {
        Self {
            app: Some(app),
            access: Access::Isolated,
        }
    }

    /// Prepare a validated offline v5 command with the exact selected folder.
    /// HOME and cwd are set before the initial load and never reset on resume.
    pub fn open_in(
        program: &crate::image::command::WindowProgram,
        args: &[String],
        grant: DesktopGrant,
        fs: &mut MemoryVolume,
    ) -> Result<Self, WindowFailure> {
        Self::with_grant(grant, fs, |files| Desktop::command(program, args, Some(files)))
    }

    /// Consume one confirmed source launch with its independently checked
    /// executable. The Files caller must authenticate the compact main and
    /// companion, bind only their registered data, and check the login epoch.
    /// No home directory, argv additions or network service survive this job.
    #[cfg(all(feature = "source-tool-network", not(target_os = "orbita")))]
    pub fn open_tool_with_network<A: crate::kernel::tcp::stack::Access>(
        program: crate::runtime::console::linked::SourceWindow,
        fs: &MemoryVolume,
        profile: orbita_net::resolver::FetchDns,
        expected: &[(&str, [u8; 32])],
    ) -> Result<Self, String> {
        program.resident_version()?;
        let mut window = Self::isolated(Desktop::open_source(program, &[])?);
        window.enable_network::<A>(fs, profile, expected)?;
        Ok(window)
    }

    #[cfg(all(feature = "source-tool-network", not(target_os = "orbita")))]
    fn enable_network<A: crate::kernel::tcp::stack::Access>(
        &mut self,
        fs: &MemoryVolume,
        profile: orbita_net::resolver::FetchDns,
        expected: &[(&str, [u8; 32])],
    ) -> Result<(), String> {
        use crate::runtime::{ip::Policy, resolver};
        if !matches!(self.access, Access::Isolated)
            || self.machine.ip != Policy::Offline
            || !self.machine.fs.resources.as_ref().is_some_and(|data| {
                data.network_grant(fs, expected).is_ok()
            })
        {
            return Err("network tool authorization lost".into());
        }
        let machine = &mut self.state().machine;
        machine.fs.mkdir_all("/etc");
        machine.fs.insert("/etc/resolv.conf", resolver::CONFIG.to_vec());
        machine.dial = Some(crate::kernel::tcp::stack::connect::<A>);
        machine.resolver = Some(resolver::Service::new::<A>(profile));
        machine.ip = Policy::Client;
        Ok(())
    }

    /// Start an unconverted offline client in one explicitly granted folder.
    /// Only the identity-bound grant survives between scheduled turns.
    #[cfg(all(feature = "source-window", not(target_os = "orbita")))]
    pub fn open_source_in(
        program: crate::runtime::console::linked::SourceWindow,
        args: &[String],
        grant: DesktopGrant,
        fs: &mut MemoryVolume,
    ) -> Result<Self, WindowFailure> {
        Self::with_grant(grant, fs, |files| Desktop::source(program, args, Some(files)))
    }

    fn with_grant<'a>(
        grant: DesktopGrant,
        fs: &'a mut MemoryVolume,
        open: impl FnOnce(DesktopFiles<'a>) -> Result<Desktop<'a>, String>,
    ) -> Result<Self, WindowFailure> {
        let files = grant.bind(fs).map_err(|_| WindowFailure::Revoked)?;
        let active = open(files).map_err(WindowFailure::Client)?;
        Ok(Self {
            app: Some(active.with_home(None)),
            access: Access::Folder(grant),
        })
    }

    /// Start the registered, offline Telegram executable on a verified
    /// private tree, with an explicit data folder in the current login.
    /// The selected directory cannot replace the application or its loader.
    #[cfg(feature = "desktop-profile")]
    pub fn telegram_in(
        root: Store,
        grant: DesktopGrant,
        fs: &mut MemoryVolume,
    ) -> Result<Self, String> {
        Self::profile_in(root, crate::profile::COMMAND, grant, fs)
    }

    #[cfg(any(feature = "desktop-profile", test))]
    fn profile_in(
        mut root: Store,
        program: &str,
        grant: DesktopGrant,
        fs: &mut MemoryVolume,
    ) -> Result<Self, String> {
        let files = grant.bind(fs).map_err(|_| "desktop folder revoked")?;
        let mut env = environment(&mut root);
        let mut machine = Machine::with_root(Root::Owned(Box::new(root)), false);
        machine.bind_files(files, "/home/user", &mut env);
        let active = Desktop::prepare(machine, &[program.into()], true, env, true)?;
        Ok(Self {
            app: Some(active.with_home(None)),
            access: Access::Folder(grant),
        })
    }

    fn state(&mut self) -> &mut Desktop<'static> {
        self.app.as_mut().expect("window outside a scheduler turn")
    }

    // No caller can return a reference tied to this tick, or use a fresh
    // grant to replace the selected directory of a parked window.
    #[inline]
    fn enter<T>(
        &mut self,
        fs: &mut MemoryVolume,
        turn: impl for<'tick> FnOnce(&mut Desktop<'tick>) -> T,
    ) -> Result<T, WindowFailure> {
        let grant = match &self.access {
            #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
            Access::Isolated if self.machine.fs.resources.is_some() => {
                #[cfg(feature = "source-tools")]
                if self.machine.fs.resources.as_ref().is_some_and(|data| {
                    #[cfg(feature = "source-tool-network")]
                    if self.machine.resolver.is_some() {
                        // Also revoke on a changed data companion. An admitted
                        // process must not read a replacement on a later turn.
                        return !data.has_tool() || data.grant(fs).is_err();
                    }
                    data.has_tool() && data.tool_grant(fs).is_err()
                }) {
                    self.access = Access::Revoked;
                    return Err(WindowFailure::Revoked);
                }
                let app = self.app.take().expect("non-reentrant scheduler turn");
                let mut active = app.with_home(None);
                active.machine.resource_access = Some(ResourceAccess::Volume(fs));
                let result = turn(&mut active);
                self.app = Some(active.with_home(None));
                return Ok(result);
            }
            Access::Isolated => return Ok(turn(self.state())),
            Access::Revoked => return Err(WindowFailure::Revoked),
            Access::Folder(grant) => grant,
        };
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if self.machine.fs.resources.as_ref().is_some_and(|data| data.grant(fs).is_err()) {
            self.access = Access::Revoked;
            return Err(WindowFailure::Revoked);
        }
        let Ok(files) = grant.bind(fs) else {
            self.access = Access::Revoked;
            return Err(WindowFailure::Revoked);
        };
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if self.machine.fs.resources.as_ref().is_some_and(|data| data.uid() != files.login_uid()) {
            self.access = Access::Revoked;
            return Err(WindowFailure::Revoked);
        }
        let app = self.app.take().expect("non-reentrant scheduler turn");
        let mut active = app.with_home(Some(files));
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if active.machine.fs.resources.is_some() {
            active.machine.resource_access = Some(ResourceAccess::Granted);
        }
        let result = turn(&mut active);
        self.app = Some(active.with_home(None));
        Ok(result)
    }

    /// Authenticate a turn before input, display service or user execution.
    /// The borrow ends on all ordinary exits, including a failed syscall.
    pub fn advance_canvas(
        &mut self,
        fs: &mut MemoryVolume,
        input: &[CanvasInput],
        millis: u32,
    ) -> Result<Step, WindowFailure> {
        self.enter(fs, |app| app.advance_canvas(input, millis))?
            .map_err(WindowFailure::Client)
    }

    /// Dispatch a private pointer departure under the same live grant
    /// as ordinary frame input. No screen coordinates cross the boundary.
    pub fn advance_pointer_leave(
        &mut self,
        fs: &mut MemoryVolume,
        millis: u32,
    ) -> Result<Step, WindowFailure> {
        self.enter(fs, |app| {
            if app.done.is_none() && app.closing.is_none()
                && let Some(owner) = &app.shown
            {
                let display = app.machine.display.as_mut().ok_or("display closed")?;
                display.pointer_leave(owner)?;
            }
            app.advance_canvas(&[], millis)
        })?
        .map_err(WindowFailure::Client)
    }

    /// Display progress while the application is stopped between turns.
    /// 0 means unavailable, 1 before connection, 2 connected, 3 initial
    /// configure sent and 4 a nonempty buffer committed. None imply scanout.
    #[cfg(feature = "source-key-proof")]
    pub fn startup_phase(&self) -> u8 {
        self.machine.outcome_phase()
    }

    /// If the first keyboard packet has been fully read by the current
    /// surface's client before any second stroke, report its prior Wayland
    /// focus. This establishes socket delivery only, not text acceptance.
    #[cfg(feature = "source-key-proof")]
    pub fn first_key_read(&self) -> Option<bool> {
        let app = self.app.as_ref()?;
        app.machine.display.as_ref()?.frame.keys.first_read(app.shown.as_ref()?)
    }

    /// State of the preceding key packet at the next input on the same
    /// presented surface. Zero means unavailable. Stages 1 through 3 mean
    /// queued, written and drained. Flags indicate pre-existing focus and
    /// a same-surface buffer commit after draining, not text acceptance.
    #[cfg(feature = "source-key-proof")]
    pub fn preceding_key(&self) -> (u8, bool, bool) {
        self.app.as_ref().and_then(|app| {
            Some(app.machine.display.as_ref()?.frame.keys.report(app.shown.as_ref()?))
        }).unwrap_or_default()
    }

    /// Reuse a frame only after acceptance by the compositor.
    pub fn recycle(&mut self, frame: WindowFrame) {
        self.state().recycle(frame)
    }

    /// Consume a completed gesture once and arm the next one. The
    /// accepted commit may include animation and does not prove display.
    #[cfg(feature = "input-profile")]
    pub fn consume_input_response(&mut self, report: impl FnOnce(&dyn core::fmt::Display)) {
        if let Some(display) = self.state().machine.display.as_mut() {
            display.frame.input.consume(report);
        }
    }

    /// Begin timing without exposing mutable execution state.
    #[cfg(feature = "launch-profile")]
    pub fn profile_launch(&mut self, now_us: fn() -> u64) {
        self.state().profile_launch(now_us)
    }

    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    /// Visit only primary groups of the same still-mapped process, once.
    /// The kernel callback observes immutable PTEs on a stopped root.
    pub fn inspect_primary(&mut self, read: impl FnMut(u64, u8, u32) -> Option<u16>) {
        let m = &mut self.state().machine;
        m.launch.inspect_primary(&m.vm, m.family.pid() == 1, read);
    }

    /// Finish timing without starting another turn.
    #[cfg(feature = "launch-profile")]
    pub fn finish_launch_profile(&mut self) -> Option<crate::runtime::LaunchProfile> {
        self.state().finish_launch_profile()
    }
}

// The kernel can inspect counters but cannot obtain a mutable Desktop and
// bypass entry with the currently active volume. Intentionally no DerefMut.
impl core::ops::Deref for ParkedDesktop {
    type Target = Desktop<'static>;
    fn deref(&self) -> &Self::Target {
        self.app.as_ref().expect("window outside a scheduler turn")
    }
}

#[cfg(test)]
mod tests;
