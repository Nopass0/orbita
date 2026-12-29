//! Kernel-side host adapters bridging shell/process contracts to kernel services.

use alloc::sync::Arc;
use crate::abi::foreign::LaunchRecords;
use crate::disk::SystemDisk;
use orbita_fs::diskfs::{OrbitaDiskFs, manual_packages::{ManualPackageStore, PackageName, Removal, MAX_IMAGE_BYTES}};
use orbita_net::{Ipv4Address, NetworkStack, StackEvent};
use orbita_process::{ProcessEngine, ProcessHost};
use orbita_shell::{ManualRemoval, ShellRuntime};
use orbita_std::{format, println, String, Vec};

/// Snapshot manual IPv4 and IPv6 servers once per download. A nonempty
/// profile stays exclusive across redirects and connection reuse.
pub(crate) fn fetch_dns(fs: &mut orbita_fs::MemoryVolume) -> orbita_net::resolver::FetchDns {
    use orbita_net::resolver::FetchDns;
    let path = "/etc/resolv.conf";
    fs.stat_path(path).ok().filter(|m| m.size_bytes <= FetchDns::MAX_FILE_BYTES as u64)
        .and_then(|_| fs.read_file_path(path).ok())
        .map(|bytes| FetchDns::from_resolv_conf(&bytes))
        .unwrap_or_default()
}

/// The kernel side of the process API: the shell process consumes stdin
/// lines (commands) and answers on stdout. Everything the process can do
/// goes through this trait implementation — it has no other access to
/// kernel structures.
pub(crate) struct ShellProcessHost<'a> {
    #[allow(dead_code)]
    pub(crate) runtime: &'a ShellRuntime,
}

impl ProcessHost for ShellProcessHost<'_> {
    fn on_stdin_line(&mut self, process: &mut orbita_process::Process, line: &str) {
        // Minimal in-process path: echo + command listing come from the
        // ORBEXEC manifest; real execution is bridged by the console loop
        // (see kernel_main) which also owns the MemoryVolume.
        let upper = line.trim();
        if upper == "exit" {
            process.request_exit(orbita_process::ExitStatus::Success);
            return;
        }
        process.fd_table.stdout.push_line(line);
    }
}

mod console_startup;
#[cfg(feature = "test-source-return")]
mod terminal;
#[cfg(feature = "test-source-return")]
pub(crate) use terminal::TerminalTiming;
#[cfg(feature = "test-source-input")]
pub(crate) use terminal::InputProbe;

/// Adapter exposing kernel services (process execution, process table,
/// networking) to the shell through the [`orbita_shell::ShellHost`] trait.
pub(crate) struct KernelShellHost<'a> {
    #[cfg(feature = "test-source-return")]
    pub(crate) terminal: Option<&'a mut TerminalTiming>,
    pub(crate) vpn_name: Option<&'a mut Option<String>>,
    pub(crate) preferences: Option<&'a mut orbita_ui::shell::Settings>,
    pub(crate) background: Option<bool>,
    pub(crate) process_engine: &'a mut Option<ProcessEngine>,
    pub(crate) net_stack: &'a mut NetworkStack,
    pub(crate) live_nic: &'a mut Option<orbita_hw::network::NetworkDevice>,
    pub(crate) system_disk: Option<(&'a mut OrbitaDiskFs, &'a mut SystemDisk)>,
}

impl orbita_shell::ShellHost for KernelShellHost<'_> {
    fn vm_gpu_test(&mut self) -> Result<String, String> {
        crate::vm::triangle_test()
    }

    fn preference(&mut self, key: &str, value: Option<&str>) -> Result<String, &'static str> {
        self.preferences.as_deref_mut().ok_or("desktop session unavailable")?.preference(key, value)
    }

    fn background(&mut self, enabled: bool) -> bool {
        if let Some(flag) = &mut self.background {
            *flag = enabled;
            return true;
        }
        false
    }

    fn jobs(&self) -> String { crate::abi::job_status() }

    fn usb_profile(&self, operation: &str) -> Result<String, &'static str> {
        #[cfg(feature = "live-usb")]
        { crate::live::session::command(operation) }
        #[cfg(not(feature = "live-usb"))]
        match operation {
            "devices" => Ok(crate::usb::devices()),
            _ => Err("USB profile requires Orbita Live"),
        }
    }

    fn exec_app(
        &mut self,
        env: &mut orbita_shell::ShellEnvironment,
        fs: &mut orbita_fs::MemoryVolume,
        path: &str,
        args: &[String],
    ) -> Result<(i32, String), String> {
        let bytes = fs
            .file_version(path)
            .map_err(|_| format!("run: cannot read {path}"))?;
        let binary = orbita_process::OrbExec::parse_version(&bytes)
            .map_err(|_| format!("run: {path} is not a valid ORBEXEC binary"))?;
        self.launch(fs, &binary, false, env, args)
    }

    fn exec_reviewed(&mut self, task: &orbita_compat::Task)
        -> Option<Result<orbita_compat::Output, orbita_compat::Error>>
    {
        Some(crate::abi::foreign::reviewed(task))
    }

    #[cfg(feature = "test-source-plan")]
    fn direct_start_us(&self) -> Option<u64> {
        let begin = crate::abi::foreign::source::micros();
        #[cfg(feature = "test-source-return")]
        if let Some(line) = self.terminal.as_deref() {
            line.arm(begin);
        }
        Some(begin)
    }

    #[cfg(feature = "test-source-return")]
    fn direct_discarded(&mut self) {
        if let Some(line) = self.terminal.as_deref_mut() {
            line.discard();
        }
    }

    #[cfg(feature = "test-source-plan")]
    fn direct_finished(&mut self, begin: u64) {
        let returned = crate::abi::foreign::source::micros();
        let output: fn(core::fmt::Arguments<'_>) = orbita_platform::log_line_fmt;
        #[cfg(feature = "test-source-return")]
        let output = if self.terminal.as_deref_mut().is_some_and(|line| line.finish(begin, returned)) {
            orbita_platform::terminal_record_fmt
        } else {
            output
        };
        output(format_args!(
            "shell-clock: direct begin_us={begin} returned_us={returned}",
        ));
    }

    #[cfg(any(feature = "test-source-plan", feature = "desktop-source-window"))]
    fn exec_source(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume, path: &str,
        source: Arc<Vec<u8>>, args: &[String], stdin: Option<Arc<Vec<u8>>>,
    ) -> Result<orbita_shell::ConsoleOutput, String> {
        if self.background == Some(true) {
            return Err("run: foreground execution required".into());
        }
        let uid = env.login_uid().unwrap_or(1000);
        use crate::abi::foreign::source::{Authority, launch};
        launch(fs, uid, path, source, Authority::Home, |fs, launch, records, _| {
            #[cfg(any(feature = "test-source-dynamic", feature = "desktop-source-window"))]
            if let orbita_compat::native::image::source::Launch::Linked(main) = launch {
                #[cfg(not(feature = "desktop-source-window"))]
                let (disk_fs, disk) = self.system_disk.as_mut()
                    .ok_or("run: system components unavailable")?;
                let mut startup = orbita_process::startup::Startup::new(
                    path, args.iter().map(String::as_str), [],
                )?.with_identity(uid, uid);
                startup.bounding_capabilities = 0;
                let files = orbita_fs::DesktopFiles::bind(fs, uid)
                    .map_err(|_| "run: desktop home access denied")?;
                return crate::abi::foreign::linked(
                    main, path,
                    #[cfg(not(feature = "desktop-source-window"))]
                    (&**disk_fs, &mut **disk),
                    startup, args, stdin, (files, env.cwd()), records,
                );
            }
            let image = launch.into_static().map_err(|_| "run: system components unavailable")?;
            self.exec_selected(env, fs, path, image, args, stdin, Some(records))
                .ok_or("run: direct foreground service unavailable")?
        })
    }

    fn exec_folder_console(
        &mut self, files: orbita_fs::DesktopFiles<'_>, name: &str,
        image: orbita_compat::native::image::ConsoleImage<'_>, args: &[String],
    ) -> Result<orbita_shell::ConsoleOutput, String> {
        if self.preferences.is_none()
            || self.background != Some(false)
            || image.program().platform() != orbita_compat::Platform::Windows
            || image.program().ia32()
            || !image.version().starts_with(b"MZ")
        {
            return Err("run: expected a foreground Windows x64 console program".into());
        }
        // The only visible filesystem root is the borrowed folder. Do not
        // inherit HOME, PWD, other shell variables or temporary elevation.
        let uid = files.login_uid();
        let mut startup = orbita_process::startup::Startup::new(
            name, args.iter().map(String::as_str), [],
        )?.with_identity(uid, uid);
        startup.bounding_capabilities = 0;
        startup.cwd = b"/home/user".to_vec();
        crate::abi::foreign::launch(image, startup, "/home/user", None, Some(files), None)
    }

    fn exec_console(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume, path: &str,
        image: orbita_compat::native::image::ConsoleImage<'_>, args: &[String],
        stdin: Option<Arc<Vec<u8>>>,
    ) -> Option<Result<orbita_shell::ConsoleOutput, String>> {
        // Use the same diagnostic path for the native control and for a
        // direct command. No serial output precedes the first user entry.
        #[cfg(feature = "test-source-plan")]
        let mut pending = LaunchRecords::default();
        #[cfg(feature = "test-source-plan")]
        let records = Some(&mut pending);
        #[cfg(not(feature = "test-source-plan"))]
        let records = None;
        self.exec_selected(env, fs, path, image, args, stdin, records)
    }

    #[cfg(feature = "v8-runtime")]
    fn exec_javascript(&mut self, expression: bool, input: Arc<Vec<u8>>)
        -> Result<orbita_shell::ConsoleOutput, String>
    {
        if self.background == Some(true) {
            return Err("js: foreground execution required".into());
        }
        crate::abi::script::console(expression, input)
    }

    fn exec_bundle(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume, path: &str,
        version: Arc<Vec<u8>>, args: &[String], stdin: Option<Arc<Vec<u8>>>,
    ) -> Result<orbita_shell::ConsoleOutput, String> {
        if self.background == Some(true) {
            return Err("run: dynamic commands require the foreground".into());
        }
        let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
        let mut startup = orbita_process::startup::Startup::new(
            path, args.iter().map(String::as_str), [],
        )?.with_identity(uid, uid);
        startup.bounding_capabilities = 0;
        let home = match orbita_fs::DesktopFiles::bind(fs, uid) {
            Ok(files) => Some((files, env.cwd())),
            // A minimal boot profile may have no desktop volume.
            Err(orbita_fs::FsError::NotFound) => None,
            Err(_) => return Err("run: desktop home access denied".into()),
        };
        crate::abi::foreign::command(version, startup, args, stdin, home)
    }

    #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
    fn start_mounted_window(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume,
        path: &str, source: Arc<dyn orbita_fs::FileSource>, args: &[String],
        folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        if self.background != Some(true) {
            return Err("Wayland requires a desktop background job".into());
        }
        let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
        let pid = crate::abi::linux_window::start_mounted(path, source, args, uid, fs, folder)?;
        Ok((0, format!("wayland started pid={pid}")))
    }

    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    fn start_source_window(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume,
        path: &str, source: Arc<Vec<u8>>, args: &[String], folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        if self.background != Some(true) {
            return Err("Wayland requires a desktop background job".into());
        }
        let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
        #[cfg(not(feature = "desktop-source-window"))]
        let (disk_fs, disk) = self.system_disk.as_mut().ok_or("bg: system components unavailable")?;
        let pid = crate::abi::linux_window::start_source(
            path, source, args, uid, fs,
            #[cfg(not(feature = "desktop-source-window"))]
            (&**disk_fs, &mut **disk),
            folder,
        )?;
        Ok((0, format!("wayland started pid={pid}")))
    }

    fn open_window(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &orbita_fs::MemoryVolume,
        source: orbita_shell::WindowSource<'_>, args: &[String], folder: Option<orbita_fs::DesktopGrant>,
    ) -> Result<(i32, String), String> {
        if self.background != Some(true) {
            return Err("Wayland requires a desktop background job".into());
        }
        let uid = env.login_uid().filter(|uid| *uid != 0).unwrap_or(1000);
        crate::abi::linux_window::start_window(source, args, uid, fs, folder)
            .map(|pid| (0, format!("wayland started pid={pid}")))
    }

    fn telegram_registered(&self, fs: &orbita_fs::MemoryVolume) -> bool {
        crate::abi::linux_window::registered(fs)
    }

    fn start_telegram(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume,
        tcp: bool,
    ) -> Result<(i32, String), String> {
        if self.background != Some(true) {
            return Err(String::from("Telegram needs a desktop background job"));
        }
        crate::abi::linux_window::start(fs, env.login_uid().unwrap_or(1000), None, tcp)
            .map(|pid| (0, format!("telegram started pid={pid}")))
    }

    fn start_telegram_in(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume,
        folder: orbita_fs::DesktopGrant,
    ) -> Result<(i32, String), String> {
        if self.background != Some(true) {
            return Err(String::from("Telegram needs a desktop background job"));
        }
        crate::abi::linux_window::start_in(fs, env.login_uid().unwrap_or(1000), folder)
            .map(|pid| (0, format!("telegram started pid={pid}")))
    }

    fn manual_packages(&mut self) -> Option<Vec<String>> {
        self.package_store().map(|store| store.names())
    }

    fn install_manual(&mut self, name: PackageName<'_>, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(String::from("manual package has invalid length"));
        }
        self.install_manual_version(name, Arc::new(bytes.to_vec()))
    }

    fn install_manual_version(&mut self, name: PackageName<'_>, bytes: Arc<Vec<u8>>) -> Result<(), String> {
        Self::parse_manual(name, &bytes)?;
        self.package_store().ok_or_else(|| String::from("system volume unavailable"))?
            .save_version(name, bytes).map_err(|err| format!("system volume: {err:?}"))
    }

    fn remove_manual(&mut self, name: PackageName<'_>) -> Result<ManualRemoval, String> {
        let removal = self.package_store().ok_or_else(|| String::from("system volume unavailable"))?
            .remove(name).map_err(|err| format!("system volume: {err:?}"))?;
        Ok(match removal {
            Removal::Absent => ManualRemoval::Absent,
            Removal::Removed => ManualRemoval::Removed,
            Removal::RemovedReclaimDeferred => ManualRemoval::ReclaimDeferred,
        })
    }

    fn exec_manual(
        &mut self, fs: &mut orbita_fs::MemoryVolume, name: PackageName<'_>,
        env: &orbita_shell::ShellEnvironment, args: &[String],
    ) -> Result<Option<(i32, String)>, String> {
        let Some(mut store) = self.package_store() else { return Ok(None) };
        let Some(bytes) = store.load_for_launch(name).map_err(|err| format!("run: manual package {err:?}"))?
            else { return Ok(None) };
        let binary = Self::parse_manual(name, &bytes).map_err(|err| format!("run: {err}"))?;
        self.launch(fs, &binary, true, env, args).map(Some)
    }

    fn process_rows(&mut self) -> Vec<(u32, String, String)> {
        self.process_engine
            .as_ref()
            .map(|engine| engine.snapshot())
            .unwrap_or_default()
    }

    fn fetch(&mut self, fs: &mut orbita_fs::MemoryVolume, command: orbita_shell::FetchCommand<'_>)
        -> Result<String, String>
    {
        use orbita_shell::FetchCommand;
        use orbita_net::stack::FetchProgress;
        match command {
            FetchCommand::Start(url) => {
                self.net_stack.shell_fetch_start(url, fetch_dns(fs))?;
                Ok(String::from("HTTP download started"))
            }
            FetchCommand::Measure(url) => {
                self.net_stack.shell_fetch_measure(url, fetch_dns(fs))?;
                Ok(String::from("HTTP measurement started"))
            }
            FetchCommand::Cancel => {
                if !self.net_stack.shell_fetch_clear() { return Err(String::from("no download")); }
                Ok(String::from("HTTP download cleared"))
            }
            FetchCommand::Poll | FetchCommand::Save(_) => {
                let progress = self.net_stack.shell_fetch_status().ok_or("no download")??;
                match (command, progress) {
                    (FetchCommand::Save(_), FetchProgress::Complete { measurement: Some(_), .. }) => {
                        Err(String::from("no file in a speed measurement"))
                    }
                    (_, FetchProgress::Complete { measurement: Some(sample), .. }) => {
                        let rate = sample.mean_kbps().ok_or("sample too short to measure")?;
                        Ok(format!("HTTP measured bytes={} ms={} first_ms={} kbit_s={rate}",
                            sample.bytes, sample.elapsed_ms, sample.first_body_ms))
                    }
                    (FetchCommand::Save(path), FetchProgress::Complete { status, body, .. }) => {
                        if !(200..300).contains(status) { return Err(format!("HTTP {status}")); }
                        if !matches!(fs.stat_path_nofollow(&path), Err(orbita_fs::FsError::NotFound)) {
                            return Err(String::from("choose a new path"));
                        }
                        fs.replace_file_path(&path, body).map_err(|error| format!("{path}: {error:?}"))?;
                        let bytes = body.len();
                        self.net_stack.shell_fetch_clear();
                        Ok(format!("HTTP saved {bytes} bytes to {path}"))
                    }
                    (FetchCommand::Save(_), _) => Err(String::from("download pending")),
                    (_, FetchProgress::Complete { status, body, .. }) => {
                        Ok(format!("HTTP {status} ready bytes={}", body.len()))
                    }
                    (_, FetchProgress::Receiving { received, total }) => {
                        let total = total.map_or_else(|| String::from("?"), |n| format!("{n}"));
                        Ok(format!("HTTP receiving {received}/{total}"))
                    }
                }
            }
        }
    }

    fn server(&mut self, fs: &mut orbita_fs::MemoryVolume, command: orbita_shell::ServerCommand)
        -> Result<String, String>
    {
        use orbita_shell::ServerCommand;
        match command {
            ServerCommand::Start { port, lan } => self.net_stack.http_start(port, lan)?,
            ServerCommand::Stop if !self.net_stack.http_stop() => return Err(String::from("not running")),
            ServerCommand::Publish(path) => {
                let metadata = fs.stat_path(&path).map_err(|err| format!("{path}: {err:?}"))?;
                if metadata.is_directory() || metadata.size_bytes > orbita_net::stack::MAX_HTTP_DOCUMENT as u64 {
                    return Err(String::from("expected a regular file up to 64 KiB"));
                }
                let bytes = fs.read_file_path(&path).map_err(|err| format!("{path}: {err:?}"))?;
                let html = path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("html"));
                self.net_stack.http_publish(&bytes, html)?;
            }
            ServerCommand::Stop | ServerCommand::Status => {}
        }
        Ok(match self.net_stack.http_status() {
            Some(status) => format!(
                "HTTP http://{}:{}/ bytes={} active={} responses={} timeouts={}",
                status.address.text(), status.port, status.document_bytes,
                status.active, status.responses, status.timeouts,
            ),
            None => String::from("HTTP stopped"),
        })
    }

    fn vpn(&mut self, fs: &orbita_fs::MemoryVolume, command: orbita_shell::VpnCommand<'_>)
        -> Result<String, String> {
        crate::gui::vpn::terminal::execute(self, fs, command)
    }

    fn network_status(&self) -> Option<String> {
        use core::fmt::Write;
        let mut out = self.net_stack.summary();
        if let Some(nic) = self.live_nic.as_ref() {
            let address = nic.address();
            let (vendor, device) = nic.pci_id();
            let stats = nic.stats();
            let _ = write!(out,
                "\ndriver={} pci={:02x}:{:02x}.{} pci_id={vendor:04x}:{device:04x}",
                nic.label(), address.bus, address.device, address.function);
            let _ = write!(out,
                "\nmac={} carrier={} speed_mbps={}\ndhcp={} arp_entries={}",
                orbita_net::MacAddress::new(nic.mac()).text(), nic.link_up(),
                nic.speed_mbps(), self.net_stack.dhcp_bound, self.net_stack.arp.len());
            let _ = write!(out,
                "\nrx_frames={} rx_bytes={} rx_dropped={}\ntx_frames={} tx_bytes={} tx_backpressure={}",
                stats.rx_frames, stats.rx_bytes, stats.rx_dropped, stats.tx_frames,
                stats.tx_bytes, stats.tx_backpressure);
            for interface in &self.net_stack.interfaces {
                for dns in &interface.ipv4_dns {
                    let _ = write!(out, "\ndns={}", dns.text());
                }
            }
        }
        Some(out)
    }

    fn ping(&mut self, target: &str) -> Result<String, String> {
        self.ping_once(target)
    }
}

impl KernelShellHost<'_> {
    fn exec_selected(
        &mut self, env: &orbita_shell::ShellEnvironment, fs: &mut orbita_fs::MemoryVolume, path: &str,
        image: orbita_compat::native::image::ConsoleImage<'_>, args: &[String],
        stdin: Option<Arc<Vec<u8>>>, records: Option<&mut LaunchRecords>,
    ) -> Option<Result<orbita_shell::ConsoleOutput, String>> {
        Some((|| {
            if self.background == Some(true) {
                return Err("run: foreground execution required".into());
            }
            let startup = console_startup::prepare(env, path, args)?;
            let uid = startup.uid;
            let home = env.vars().get("HOME").map(String::as_str)
                .filter(|home| home.starts_with('/')).unwrap_or("/home/user");
            let files = match orbita_fs::DesktopFiles::bind(fs, uid) {
                Ok(files) => Some(files),
                Err(orbita_fs::FsError::NotFound) => None,
                Err(_) => return Err("run: desktop home access denied".into()),
            };
            #[cfg(feature = "test-source-return")]
            let mut records = records;
            #[cfg(feature = "test-source-return")]
            if self.background == Some(false)
                && image.program().platform() == orbita_compat::Platform::Linux
                && !image.program().ia32()
                && let Some(line) = self.terminal.as_deref_mut()
                && let Some(queue) = records.as_deref_mut()
                && let Some(begin) = line.claim()
            {
                queue.request_terminal();
                let result = crate::abi::foreign::launch(image, startup, home, stdin, files, Some(queue));
                if result.is_ok() && queue.is_deferred() {
                    line.completed(begin);
                    #[cfg(feature = "test-source-input")]
                    if let Ok(streams) = &result {
                        line.sample(streams.status, &streams.stdout, &streams.stderr);
                    }
                }
                return result;
            }
            crate::abi::foreign::launch(image, startup, home, stdin, files, records)
        })())
    }

    /// Lend only the protected system volume, never the delivery image.
    fn package_store(&mut self) -> Option<ManualPackageStore<'_, SystemDisk>> {
        if cfg!(feature = "live-usb") { return None; }
        self.system_disk.as_mut().map(|(fs, disk)| ManualPackageStore::new(&mut **fs, &mut **disk))
    }

    /// Check size, ORBEXEC format and identity without granting root privileges.
    pub(crate) fn parse_manual(name: PackageName<'_>, bytes: &Arc<Vec<u8>>) -> Result<orbita_process::OrbExec, String> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(String::from("manual package has invalid length"));
        }
        let binary = orbita_process::OrbExec::parse_version(bytes)
            .map_err(|_| String::from("invalid ORBEXEC image"))?;
        if binary.name() != name.as_str() || binary.requires_root() || binary.payload().is_empty() {
            return Err(String::from("manual package name, privileges or payload invalid"));
        }
        orbita_abi::image::Image::parse(binary.payload())
            .map_err(|err| format!("invalid native image ({err:?}), rebuild the package"))?;
        Ok(binary)
    }

    /// Launch through the existing native loader, requiring ring 3 for disk packages.
    fn launch(
        &mut self, fs: &mut orbita_fs::MemoryVolume, binary: &orbita_process::OrbExec,
        manual: bool,
        env: &orbita_shell::ShellEnvironment, args: &[String],
    ) -> Result<(i32, String), String> {
        if crate::vm::active() && !crate::paging_setup::app_region_is_user() {
            return Err(String::from("run: this VM profile does not provide isolated processes"));
        }
        let net_info = self.net_stack.summary();
        // `run` executes as a ring-3 user process when the app region is
        // USER-mapped (post stage-A switch); falls back to ring 0.
        let ring3 = crate::paging_setup::app_region_is_user();
        if !ring3 && (manual || binary.manifest().get("requires").is_some_and(|s| s == "ring3")) {
            return Err(String::from("run: package requires ring 3"));
        }
        if cfg!(feature = "live-usb") && !ring3 {
            return Err(String::from("run: native applications need a ring-3 address space in live mode"));
        }
        let mut startup = orbita_process::startup::Startup::new(binary.name(), args.iter().map(String::as_str),
            env.vars().iter().map(|(k, v)| (k.as_str(), v.as_str())))?;
        if let Some(uid) = env.login_uid() {
            if !ring3 {
                return Err(String::from("run: signed-in sessions require ring 3"));
            }
            // Temporary desktop administration never elevates an ordinary
            // downloaded app. Explicit root images are foreground-only.
            if binary.requires_root() {
                if env.effective_uid() != 0 || self.background == Some(true) {
                    return Err(String::from("run: foreground root authorization required"));
                }
            } else {
                startup = startup.with_identity(uid, uid);
                startup.bounding_capabilities = 0;
            }
        }
        if self.background == Some(true) {
            return crate::abi::start_background(binary.name(), net_info, binary.payload(), startup, None)
                .map(|pid| (0, format!("{} started pid={pid}", binary.name())));
        }
        #[cfg(feature = "v8-runtime")]
        if ring3 && binary.name() == "browser"
            && matches!(args.first().map(String::as_str), Some("--ports" | "--devtools" | "--dump" | "--js"))
        {
            let run = crate::abi::script::client::foreground(fs, net_info, binary.payload(), startup)?;
            return Ok((run.code, run.stdout.join("\n")));
        }
        let run = crate::abi::exec_native(fs, net_info, binary.payload(), ring3, startup)?;
        println!("Orbita OS: app {} exited with code {}", binary.name(), run.code);
        Ok((run.code, run.stdout.join("\n")))
    }

    /// One bounded ping attempt: ARP-resolve the target if needed, send an
    /// ICMP echo request, and poll the NIC until a reply or timeout.
    fn ping_once(&mut self, target: &str) -> Result<String, String> {
        let Some(nic) = self.live_nic.as_mut() else {
            return Err(String::from("ping: no live network interface"));
        };
        let Ok(address) = target.parse::<core::net::Ipv4Addr>() else {
            return Err(format!("ping: invalid address `{target}`"));
        };
        let destination = Ipv4Address::new(address.octets());
        let Some((_, hop)) = self.net_stack.route(destination) else {
            return Err(format!("ping {target}: no route"));
        };

        // Resolve the gateway for a remote destination, not its public IP.
        if !self.net_stack.vpn_routes(destination) && self.net_stack.arp.lookup(hop.0).is_none() {
            self.net_stack.send_arp_request(hop);
            flush_tx(self.net_stack, nic);
            let deadline = crate::gui::now_s() + 1.0;
            for _ in 0..2_000_000 {
                nic.drain_rx_with(|frame| { self.net_stack.receive(frame); });
                if self.net_stack.arp.lookup(hop.0).is_some() || crate::gui::now_s() >= deadline {
                    break;
                }
                core::hint::spin_loop();
            }
        }

        let sent = self.net_stack.send_icmp_echo_request(destination, 0x0B17, 1);
        if !sent {
            return Err(format!("ping {target}: arp resolution failed"));
        }
        flush_tx(self.net_stack, nic);

        let deadline = crate::gui::now_s() + 2.0;
        for _ in 0..4_000_000 {
            let mut replied = false;
            nic.drain_rx_with(|frame| {
                replied |= self.net_stack.receive(frame).iter().any(|event| {
                    matches!(event, StackEvent::IcmpEchoReply { source, sequence: 1 } if *source == destination)
                });
            });
            flush_tx(self.net_stack, nic);
            if replied {
                let stats = nic.stats();
                return Ok(format!(
                    "reply from {target}: icmp_seq=1 (rx={} tx={})",
                    stats.rx_frames, stats.tx_frames
                ));
            }
            if crate::gui::now_s() >= deadline {
                break;
            }
            core::hint::spin_loop();
        }
        Err(format!("ping {target}: request timed out"))
    }
}

/// Push every queued TX frame through the NIC.
fn flush_tx(net_stack: &mut NetworkStack, nic: &mut orbita_hw::network::NetworkDevice) {
    net_stack.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
}
