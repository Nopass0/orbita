//! Рабочий стол Orbita (дизайн-система `orbita-ui`) в ядре.
//!
//! Главный цикл графического режима:
//!
//! ```mermaid
//! flowchart TD
//!     N[сеть: DHCP, Ethernet, TCP-эхо] --> I
//!     I[ввод: PS/2 клавиатура + virtio-tablet] --> F[Desktop::frame]
//!     F --> R{virtio-gpu с virgl?}
//!     R -->|да| G[GpuRenderer: TGSI-шейдеры через OpenGL хоста]
//!     R -->|нет| S[SoftRenderer → UEFI GOP]
//!     G --> T[время кадра, FPS]
//!     S --> T
//!     T --> N
//! ```
//!
//! Оболочка получает систему через [`KernelPort`]: терминал рабочего стола
//! исполняет команды настоящим shell'ом ядра (`run`, `ps`, `ping`, файлы
//! тома в памяти с синхронизацией на диск).

extern crate alloc;

mod native;
#[cfg(feature = "desktop-input-turn")]
mod button_turn;
pub(crate) mod telegram_log;
#[cfg(feature = "test-kit")]
pub(crate) mod between;
#[cfg(feature = "test-win-input")]
mod win_input;
#[cfg(feature = "test-kit")]
use between::{charge, Part};
mod vulkan;
use orbita_virgl::renderer::compute::Outcome;
use vulkan::Renderer;

#[cfg(feature = "screenshot-preview")]
mod screenshot_preview;
#[cfg(feature = "screenshot-notice-open-pilot")]
mod screenshot_viewer;

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use core::cell::Cell;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use orbita_fs::{MemoryVolume, VolumeInspector};
use orbita_hw::virtio_gpu::{
    MAX_CAPSET_INFO_REQUESTS, GpuError, Resource3d, VirtioGpu, is_venus_capset,
    venus_prerequisites,
};
use orbita_hw::virtio_input::VirtioTablet;
use orbita_hw::{PciInventory, VirtioDeviceType, poll_ps2_data};
use orbita_net::NetworkStack;
use orbita_process::ProcessEngine;
use orbita_shell::{ShellEnvironment, ShellOutput, ShellRuntime, TerminalInput};
use orbita_std::println;
mod monitors;
mod raster;
mod thumbnails;
#[cfg(feature = "phone")]
mod apk_scan;
mod accounts;
pub(crate) mod vpn;
mod playback;
mod devices;
pub(crate) use raster::log_desktop;
use orbita_ui::gfx::soft::SoftRenderer;
use orbita_ui::gfx::timing::{FrameStamp, FrameTimings};
use orbita_ui::input::keyboard_pointer::KeyboardPointer;
use orbita_ui::input::session_layouts::SessionLayouts;
use orbita_ui::input::layout_shortcut::LayoutPreference;
use orbita_ui::input::set1::KeyDecoder;
#[cfg(feature = "screenshot-notice-open-pilot")]
use orbita_ui::input::layout_shortcut::LayoutShortcut;
use orbita_ui::input::{FrameInput, MouseButtons};
use orbita_ui::system::{DirEntry, ExecOutput, SysInfo, SystemPort, TerminalOutput, WallClock};
use orbita_ui::{Desktop, Vec2};
use orbita_video::Framebuffer;
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc};

use crate::disk::{SystemDisk, KEYBOARD_LAYOUT_PATH};
use crate::hosts::KernelShellHost;
use orbita_fs::diskfs::OrbitaDiskFs;

/// Указатели на состояние ядра, которое живёт в кадре `kernel_main`
/// (функция никогда не возвращается, поэтому указатели валидны всегда).
/// Ядро однопоточно; ссылки из них создаются только на время одного вызова.
#[derive(Clone, Copy)]
pub(crate) struct KernelRefs {
    pub fs: *mut MemoryVolume,
    pub env: *mut ShellEnvironment,
    pub procs: *mut Option<ProcessEngine>,
    pub net: *mut NetworkStack,
    pub nic: *mut Option<orbita_hw::network::NetworkDevice>,
    pub disk: *mut Option<(OrbitaDiskFs, SystemDisk, String)>,
}

/// [`SystemPort`] ядра: shell, файлы, сеть, часы RTC.
struct KernelPort {
    #[cfg(feature = "test-win-input")]
    win_input: Rc<win_input::Probe>,
    #[cfg(feature = "test-android-bootstrap")]
    apk_probe: orbita_apk::storage::ProbeSession,
    #[cfg(feature = "test-source-return")]
    terminal: crate::hosts::TerminalTiming,
    #[cfg(feature = "test-source-input")]
    input_probe: Rc<crate::hosts::InputProbe>,
    vpn_name: Option<String>,
    devices: devices::PlatformDevices,
    debug_usb: Option<orbita_hw::xhci_debug::SerialPort>,
    next_report: u64,
    k: KernelRefs,
    runtime: ShellRuntime,
    info: SysInfo,
    // Only the render loop can publish a successfully initialized backend.
    active_renderer: Rc<Cell<Renderer>>,
    vulkan_adapter: Option<String>,
}

struct Collect {
    lines: Vec<String>,
    clear: bool,
}

impl ShellOutput for Collect {
    fn write_line(&mut self, line: &str) {
        for l in line.split('\n') {
            self.lines.push(l.to_string());
        }
    }
    fn diagnostic(&mut self, message: &str) {
        self.lines.push(alloc::format!("stderr: {message}"));
    }
    fn set_status(&mut self, _status: &str) {}
    fn clear(&mut self) {
        self.lines.clear();
        self.clear = true;
    }
}

impl KernelPort {
    fn start_telegram(&mut self, reserved: u64, tcp: bool) -> Result<u32, String> {
        #[cfg(feature = "test-kit")]
        let request = between::now_ns();
        // SAFETY: BSP-only desktop boundary, outside any mutable volume or shell borrow.
        let fs = unsafe { &*self.k.fs };
        let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
        #[cfg(feature = "test-kit")]
        between::Admission::RequestLog.begin();
        // The loader runs synchronously on the BSP. Keep both short records
        // on that same writer so an AP cannot report the request after load.
        orbita_platform::log_record_fmt(format_args!("{}", telegram_log::Record::Request));
        #[cfg(feature = "test-kit")]
        between::Admission::Session.begin();
        let pid = crate::abi::linux_window::start(fs, uid, Some(reserved), tcp)?;
        #[cfg(feature = "test-kit")]
        let grant = tcp.then(between::now_ns);
        if tcp {
            orbita_platform::log_record_fmt(format_args!("{}", telegram_log::Record::Grant));
        }
        #[cfg(feature = "test-kit")]
        between::admission_parts(pid, request, grant);
        Ok(pid)
    }

    fn execute_shell(&mut self, input: TerminalInput<'_>,
        preferences: Option<&mut orbita_ui::shell::Settings>, interactive: bool) -> TerminalOutput
    {
        let mut out = Collect { lines: Vec::new(), clear: false };
        // SAFETY: см. KernelRefs — однопоточно, ссылки только на время вызова.
        let (fs, env) = unsafe { (&mut *self.k.fs, &mut *self.k.env) };
        #[cfg(feature = "test-android-bootstrap")]
        if let TerminalInput::Line(line) = &input
            && let Some(settings) = preferences.as_deref() && line.starts_with("apk-prologue ")
        {
            // Only the graphical terminal supplies settings and its own cwd.
            let uid = env.login_uid().unwrap_or(1000);
            #[cfg(feature = "test-android-source-usb")]
            let start = between::now_ns();
            let (status, report) = orbita_apk::storage::probe_command_with_zone(
                &mut self.apk_probe, fs, uid, env.cwd(), line, settings.android_time_zone(),
            );
            #[cfg(feature = "test-android-source-usb")]
            let elapsed = between::now_ns().saturating_sub(start);
            env.set_last_status(status);
            let lines: Vec<String> = report.lines().map(String::from).collect();
            for row in &lines { println!("{row}"); }
            #[cfg(feature = "test-android-source-usb")]
            println!("apk-usb: command status={status} elapsed_ns={elapsed}");
            return (ExecOutput { status, lines, clear: false }, None);
        }
        let mut host = unsafe {
            KernelShellHost {
                #[cfg(feature = "test-source-return")]
                terminal: preferences.is_some().then_some(&mut self.terminal),
                preferences,
                vpn_name: Some(&mut self.vpn_name),
                background: Some(false),
                process_engine: &mut *self.k.procs,
                net_stack: &mut *self.k.net,
                live_nic: &mut *self.k.nic,
                system_disk: (*self.k.disk).as_mut().map(|(fs, disk, _)| (fs, disk)),
            }
        };
        let question = match input {
            TerminalInput::Line(line) if !interactive => {
                self.runtime.execute_line(env, fs, &mut out, &mut host, line);
                None
            }
            other => self.runtime.execute_terminal(env, fs, &mut out, &mut host, other),
        };
        (ExecOutput { lines: out.lines, clear: out.clear, status: env.last_status() }, question)
    }

    fn terminal_turn(&mut self, cwd: &mut String, settings: &mut orbita_ui::shell::Settings,
        input: TerminalInput<'_>, interactive: bool) -> TerminalOutput
    {
        #[cfg(feature = "test-source-return")]
        { self.terminal = Default::default(); }
        #[cfg(feature = "test-kit")]
        let declined = matches!(&input, TerminalInput::Reply(_, false));
        // SAFETY: the foreground shell owns this environment until the call returns.
        unsafe { (*self.k.env).swap_cwd(cwd) };
        let output = self.execute_shell(input, Some(settings), interactive);
        unsafe { (*self.k.env).swap_cwd(cwd) };
        #[cfg(feature = "test-kit")]
        if output.1.is_some() {
            println!("Orbita OS: terminal question pending");
        } else if declined {
            println!("Orbita OS: terminal question cancelled status={}", output.0.status);
        }
        output
    }
}

impl SystemPort for KernelPort {
    #[cfg(feature = "v8-runtime")]
    fn wide_classic_scripts(&self) -> bool {
        crate::abi::script::wide_classic()
    }

    #[cfg(feature = "v8-runtime")]
    fn large_classic_scripts(&self) -> bool {
        crate::abi::script::large_classic()
    }

    #[cfg(feature = "v8-runtime")]
    fn open_v8(&mut self, group: u64, url: &str, max_source: usize) -> Option<Box<dyn orbita_ui::system::V8Port>> {
        crate::abi::script::open(group, url, max_source)
    }

    fn account_store(&mut self, _: accounts::Authority) -> accounts::Storage {
        self.read_accounts()
    }

    fn account_commit(&mut self, _: accounts::Authority, bytes: &[u8]) -> bool {
        self.write_accounts(bytes)
    }

    fn account_identity(&mut self, _: accounts::Authority, change: accounts::Identity<'_>) -> bool {
        self.select_account(change)
    }

    fn account_switch_allowed(&self) -> bool { crate::abi::account_switch_allowed() }

    fn ui_action(&mut self) -> Option<(String, Vec<String>)> {
        // SAFETY: only the GUI owns the session between shell evaluations.
        unsafe { (*self.k.env).take_ui_action() }
    }

    fn account_request(&mut self) -> Option<String> {
        // SAFETY: only the GUI thread drains commands from this environment.
        unsafe { (*self.k.env).take_account_request() }
    }

    fn module_task(&mut self, task: orbita_modules::Task)
        -> orbita_ui::system::ThumbnailRequest<Result<orbita_modules::Candidate, orbita_modules::Error>>
    {
        if orbita_arch_x86_64::smp_ap::online_workers() == 0 {
            return orbita_ui::system::cooperative_module(task);
        }
        thumbnails::schedule("module", || Some(task), |task| Some(task.execute()))
    }
    fn account_job(&mut self, task: accounts::Task) -> orbita_ui::system::ThumbnailRequest<accounts::Answer> {
        thumbnails::schedule("account", || Some(task), accounts::Task::run)
    }

    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        #[cfg(target_os = "uefi")]
        { getrandom::getrandom(bytes).is_ok() }
        #[cfg(not(target_os = "uefi"))]
        { let _ = bytes; false }
    }

    fn debug_usb(&mut self,sample:Option<orbita_ui::system::DebugSample>) -> orbita_ui::system::DebugUsb {
        use orbita_hw::xhci_debug::Link;
        use orbita_ui::system::DebugUsb;
        let Some(port)=&mut self.debug_usb else {return DebugUsb::Missing};
        let Some(sample)=sample else {
            if port.link()!=Link::Off {port.stop();}
            self.next_report=0;
            return DebugUsb::Off;
        };
        // SAFETY: the GUI has exclusive access to the session environment.
        if !unsafe{(*self.k.env).can_administer()} {
            port.stop();
            return DebugUsb::Denied;
        }
        let old=port.link();
        if old==Link::Off {port.start(sample.ms);}
        let link=port.poll(sample.ms);
        if link!=old {println!("Orbita OS: USB diagnostics {:?} {:?}",link,port.error());}
        match link {
            Link::Starting=>DebugUsb::Connecting,
            Link::Ready=>{
                if port.writable() && sample.ms>=self.next_report {
                    let record=format!("ORB/1 t={} fps={} ui_us={} render_us={}\r\n",
                        sample.ms,sample.fps,sample.ui_us,sample.render_us);
                    if port.try_send(record.as_bytes(),sample.ms) {self.next_report=sample.ms.saturating_add(1000);}
                }
                DebugUsb::Online(port.sent())
            }
            Link::Failed=>DebugUsb::Failed,
            Link::Unplugged=>DebugUsb::Disconnected,
            Link::Off=>DebugUsb::Off,
        }
    }

    fn service_io(&mut self, ms: u64) {
        self.devices.service_link(ms);
    }

    fn nearby(&mut self) -> Option<&mut orbita_mobile::nearby::Link> {
        self.devices.nearby()
    }

    fn store_nearby_copy(&mut self, name: &str, bytes: &[u8]) -> Result<String, String> {
        // SAFETY: the GUI event loop exclusively owns this guest volume
        // while executing the synchronous receipt callback.
        let fs = unsafe { &mut *self.k.fs };
        orbita_ui::system::nearby::store_copy(fs, name, bytes)
    }

    fn devices(&mut self, ms: u64) -> orbita_mobile::Devices {
        self.devices.poll(ms)
    }

    fn camera_frame(&mut self, owner: u64) -> orbita_mobile::camera::Capture {
        self.devices.camera_frame(owner)
    }

    #[cfg(feature = "test-kit")]
    fn bluetooth(&self) -> orbita_ui::system::bluetooth::Summary {
        self.devices.bluetooth()
    }

    #[cfg(feature = "test-kit")]
    fn inspect_usb_hci(&mut self, instance: u64) -> bool {
        crate::usb::inspect_hci(instance)
    }

    fn mobile_action(&mut self, ms: u64, action: orbita_mobile::Action) -> bool {
        self.devices.submit(ms, action)
    }

    fn vibrate(
        &mut self,
        ms: u64,
        device: orbita_mobile::haptics::Device,
        action: orbita_mobile::haptics::Action,
    ) -> bool {
        self.devices.vibrate(ms, device, action)
    }

    fn terminal_window(&mut self, id: u64, attached: bool) {
        let state = if attached { "opened" } else { "closed" };
        raster::log_desktop(format_args!("desktop: builtin terminal {state} window={id}"));
    }

    fn settings_opened(&mut self, id: u64, section: &'static str) {
        raster::log_desktop(format_args!(
            "desktop: builtin settings opened section={section} window={id}"
        ));
    }

    fn desktop_program(&self, name: &str) -> orbita_ui::system::DesktopProgram {
        // SAFETY: desktop queries run on the BSP outside the volume's mutable phases.
        crate::abi::linux_window::status(name, unsafe { &*self.k.fs })
    }

    fn desktop_icon(&self, name: &str) -> Option<orbita_ui::view_updates::WindowIcon> {
        crate::abi::linux_window::icon(name)
    }

    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    fn pick_source_window(&mut self, path: &str) -> Option<orbita_ui::system::source_window::Selection> {
        // SAFETY: Files callbacks run on the BSP during desktop.frame with
        // exclusive volume access. No reference survives the gesture.
        let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
        orbita_ui::system::source_window::Selection::capture(unsafe { &mut *self.k.fs }, uid, path)
    }

    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    fn pick_source_folder(&mut self, path: &str) -> Option<orbita_ui::system::source_window::Folder> {
        // SAFETY: the Files callback has the same exclusive BSP borrow as pick_source_window.
        let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
        let folder = orbita_ui::system::source_window::Folder::capture(unsafe { &mut *self.k.fs }, uid, path);
        #[cfg(feature = "test-source-window")]
        if folder.is_some() {
            orbita_platform::log_record_fmt(format_args!("desktop: files folder offered"));
        }
        folder
    }

    #[cfg(any(feature = "test-source-window", feature = "desktop-source-window"))]
    fn start_picked_source(
        &mut self, path: &str, selection: &orbita_ui::system::source_window::Selection,
        folder: Option<orbita_ui::system::source_window::Folder>,
    ) -> Result<u32, orbita_ui::system::source_window::Failure> {
        use orbita_ui::system::source_window::Failure;
        #[cfg(feature = "test-source-window")]
        let request = crate::abi::foreign::source::micros();
        let result = (|| {
            // SAFETY: same exclusive GUI boundary as execute_shell. The
            // disk and RAM volume are disjoint and borrowed for this call.
            let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
            let fs = unsafe { &mut *self.k.fs };
            #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
            if selection.mounted() {
                let (handle, grant) = selection.resolve_mounted_offline(fs, uid, path, folder)?;
                return crate::abi::linux_window::start_mounted(path, handle, &[], uid, fs, grant)
                    .map_err(|_| Failure::Unavailable);
            }
            let version = selection.resolve(fs, uid, path)?;
            let grant = folder.map(|folder| folder.grant(fs, uid)).transpose()?;
            #[cfg(not(feature = "desktop-source-window"))]
            let (system, disk, _) = unsafe { &mut *self.k.disk }.as_mut().ok_or(Failure::Unavailable)?;
            crate::abi::linux_window::start_source(
                path, version, &[], uid, fs,
                #[cfg(not(feature = "desktop-source-window"))]
                (&*system, disk),
                grant,
            ).map_err(|_| Failure::Unavailable)
        })();
        #[cfg(feature = "test-source-window")]
        {
            let pid = result.unwrap_or(0);
            let status = match result {
                Ok(_) => "queued",
                Err(Failure::Changed) => "changed",
                Err(Failure::Access) => "access",
                Err(Failure::Unavailable) => "unavailable",
            };
            orbita_platform::log_record_fmt(format_args!(
                "desktop: files source {status} pid={pid} request_us={request}",
            ));
        }
        result
    }

    #[cfg(feature = "desktop-usb-files")]
    fn source_tcp_candidate(&self, path: &str) -> Option<&'static str> {
        // SAFETY: same BSP metadata borrow as desktop_program. The catalog
        // compares the mounted handle without opening an application.
        let file = crate::boot::packages::desktop::disk_source(unsafe { &*self.k.fs }, path).ok()?;
        #[cfg(feature = "desktop-usb-tools")]
        if let Some((title, _)) = crate::boot::packages::desktop::tool_network_profile(
            path, file.range_len()?,
        ) {
            return Some(title);
        }
        orbita_linux_abi::runtime::wayland::SourceTcp::candidate(path, file.range_len()?)
    }

    #[cfg(feature = "desktop-usb-files")]
    fn start_picked_source_tcp(
        &mut self, path: &str, selection: &orbita_ui::system::source_window::Selection,
    ) -> Result<u32, orbita_ui::system::source_window::Failure> {
        use orbita_ui::system::source_window::Failure;
        // SAFETY: same exclusive Files callback as start_picked_source.
        let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
        let fs = unsafe { &mut *self.k.fs };
        let file = selection.resolve_mounted(fs, uid, path)?;
        crate::abi::linux_window::start_mounted_tcp(path, file, uid, fs)
            .map_err(|_| Failure::Unavailable)
    }

    fn start_telegram_online(&mut self, reserved: u64) -> Option<Result<u32, String>> {
        Some(self.start_telegram(reserved, true))
    }

    fn start_window(&mut self, name: &str, arg: Option<&str>, reserved: u64) -> Option<Result<u32, String>> {
        if name == "telegram" && arg.is_none() {
            return Some(self.start_telegram(reserved, false));
        }
        // Take literal arguments to the loader. A path containing spaces or
        // shell punctuation must never be evaluated as a command line.
        #[cfg(feature = "test-kit")]
        let request = between::now_ns();
        let result = (|| {
            if !matches!(name, "terminal" | "editor" | "explorer" | "preferences" | "browser"
                | "about" | "monitor" | "calculator" | "settings" | "files" | "images" | "video" | "paint" | "office") {
                return Err(String::from("Unknown window package"));
            }
            let ext = if cfg!(feature = "live-usb") { "orbexec" } else { "orbpkg" };
            let path = format!("/apps/{name}.{ext}");
            // SAFETY: window launches occur in desktop.frame on the BSP, outside
            // of the ABI and with no other live RAM volume borrow.
            let raw = unsafe { (&*self.k.fs).file_version(&path) }.map_err(|_| format!("Missing {path}"))?;
            let binary = orbita_process::OrbExec::parse_version(&raw).map_err(|_| format!("Invalid {path}"))?;
            if binary.name() != name { return Err(format!("Wrong package in {path}")); }
            let env = unsafe { &*self.k.env };
            let launch = orbita_process::startup::Startup::new(name, arg.into_iter(),
                env.vars().iter().map(|(k,v)| (k.as_str(),v.as_str())))?;
            let net = unsafe { (&*self.k.net).summary() };
            crate::abi::start_background(name, net, binary.payload(), launch, Some(reserved))
        })();
        #[cfg(feature = "test-kit")]
        if let Ok(pid) = &result {
            between::admitted(name, *pid, request);
        }
        Some(result)
    }

    fn info(&self) -> SysInfo {
        let mut info = self.info.clone();
        if self.active_renderer.get() == Renderer::NativeVulkan {
            info.renderer = String::from("Vulkan · Orbita VM");
        } else if self.active_renderer.get() == Renderer::Vulkan {
            info.gpu = self
                .vulkan_adapter
                .clone()
                .unwrap_or_else(|| String::from("virtio-gpu"));
            info.renderer = String::from("Vulkan · Venus");
        } else if self.active_renderer.get() == Renderer::Virtio2d {
            info.gpu = String::from("virtio-gpu 2D");
            info.renderer = String::from("CPU · VirtIO");
        } else if self.active_renderer.get() == Renderer::Virgl {
            info.gpu = String::from("virtio-gpu (виртуальный адаптер)");
            info.renderer = String::from("GPU · virgl · OpenGL хоста");
        }
        info
    }

    fn exec(&mut self, line: &str) -> ExecOutput {
        self.execute_shell(TerminalInput::Line(line), None, false).0
    }

    fn exec_session(&mut self, cwd: &mut String, line: &str, settings: &mut orbita_ui::shell::Settings) -> ExecOutput {
        self.terminal_turn(cwd, settings, TerminalInput::Line(line), false).0
    }

    fn exec_terminal(&mut self, cwd: &mut String, settings: &mut orbita_ui::shell::Settings,
        input: TerminalInput<'_>) -> TerminalOutput
    {
        self.terminal_turn(cwd, settings, input, true)
    }

    /// Runs `line` in this window, returns command output, and preserves the
    /// default directory. `cwd` retains any directory change by the command.
    fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput {
        // SAFETY: KernelRefs is single-threaded. The brief mutable references
        // end before exec reborrows the environment to run the line.
        unsafe { (*self.k.env).swap_cwd(cwd) };
        let output = self.exec(line);
        unsafe { (*self.k.env).swap_cwd(cwd) };
        output
    }

    #[cfg(feature = "test-source-return")]
    fn terminal_result(&mut self, status: u32) {
        if let Some(record) = self.terminal.take(status, crate::abi::foreign::source::micros) {
            orbita_platform::terminal_record_fmt(format_args!("{record}"));
            #[cfg(feature = "test-source-input")]
            self.input_probe.completed(&record);
        }
    }

    fn begin_install(&mut self, line: &str) -> Option<Result<String, String>> {
        use orbita_fs::diskfs::manual_packages::ManualPackageStore;
        if cfg!(feature = "live-usb") { return None; }
        let name = orbita_shell::interactive_install(line)?;
        // SAFETY: this synchronous check does not outlive the GUI borrow.
        if !unsafe { (*self.k.env).can_administer() } {
            return Some(Err(String::from("pkg: administrator required")));
        }
        // SAFETY: KernelRefs belong to the GUI thread. No alias escapes the call.
        let (fs, disk, _) = unsafe { &mut *self.k.disk }.as_mut()?;
        let mut start = || {
            let key = name.as_str();
            let path = format!("/pkg/{key}.orbpkg");
            // SAFETY: the GUI loop exclusively owns the in-memory volume here.
            let ram = unsafe { &mut *self.k.fs };
            let meta = ram.stat_path(&path).map_err(|_| format!("pkg install: {key} not in /pkg"))?;
            if meta.is_directory() || !(1..=orbita_fs::diskfs::manual_packages::MAX_IMAGE_BYTES as u64).contains(&meta.size_bytes) {
                return Err(format!("pkg install: invalid length for {key}"));
            }
            let bytes = ram.file_version(&path).map_err(|_| format!("pkg install: cannot read {key}"))?;
            KernelShellHost::parse_manual(name, &bytes)?;
            ManualPackageStore::new(fs, disk).begin_install_version(name, bytes)
                .map_err(|e| format!("pkg install: {e:?}"))?;
            println!("Orbita OS: pkg install started {key}");
            Ok(String::from(key))
        };
        let result = start();
        if result.is_err() { unsafe { (*self.k.env).set_last_status(1) }; }
        Some(result)
    }

    fn java_snapshot(&mut self, format: orbita_jvm::Format, path: &str) -> Result<orbita_jvm::Task, orbita_jvm::Error> {
        // SAFETY: the GUI thread returns only an immutable copy from this volume.
        orbita_jvm::storage::snapshot(unsafe { &*self.k.fs }, format, path, &[])
    }

    fn java_review(&mut self, task: orbita_jvm::Task)
        -> orbita_ui::system::ThumbnailRequest<Result<orbita_jvm::Info, orbita_jvm::Error>>
    {
        thumbnails::schedule("java review", || Some(task), |task| Some(task.inspect()))
    }

    fn java_task(&mut self, cwd: &str, line: &str) -> Option<Result<orbita_jvm::Task, orbita_jvm::Error>> {
        // SAFETY: only an immutable copy leaves this GUI-thread volume borrow.
        orbita_shell::interactive_java(unsafe { &*self.k.fs }, cwd, line)
    }

    fn java_run(&mut self, task: orbita_jvm::Task)
        -> orbita_ui::system::ThumbnailRequest<Result<orbita_jvm::Output, orbita_jvm::Error>>
    {
        if orbita_arch_x86_64::smp_ap::online_workers() == 0 {
            return orbita_ui::system::ThumbnailRequest::Ready(Some(task.run_inline()));
        }
        thumbnails::schedule("java", || Some(task), |task| Some(task.run()))
    }

    fn compat_review(&mut self, path: &str) -> Result<orbita_compat::Review, orbita_compat::Error> {
        // SAFETY: only the GUI thread reads the volume during presentation.
        orbita_compat::storage::review(unsafe { &*self.k.fs }, path)
    }

    fn compat_catalog(&mut self) -> Result<Vec<String>, orbita_compat::Error> {
        // SAFETY: no volume borrow escapes the foreground list operation.
        orbita_compat::storage::catalog(unsafe { &*self.k.fs })
    }

    fn compat_apply(&mut self, change: &orbita_compat::Portable) -> Result<(), orbita_compat::Error> {
        // SAFETY: the GUI exclusively owns this volume. Revalidation and
        // the single file change finish before control returns to the UI.
        orbita_compat::storage::apply(unsafe { &mut *self.k.fs }, change)
    }

    fn compat_snapshot(&mut self, path: &str) -> Result<orbita_compat::Task, orbita_compat::Error> {
        // SAFETY: this GUI-thread borrow only produces an owned local snapshot.
        orbita_compat::storage::snapshot(unsafe { &*self.k.fs }, path, &[])
    }

    fn compat_task(&mut self, cwd: &str, line: &str) -> Option<Result<orbita_compat::Invocation, orbita_compat::Error>> {
        // SAFETY: only the GUI thread can access the volume while presenting.
        orbita_shell::interactive_compat_job(unsafe { &*self.k.fs }, cwd, line)
    }

    fn compat_save(&mut self, destination: orbita_compat::Destination, text: &str) -> Result<(), orbita_compat::Error> {
        // SAFETY: the GUI thread exclusively owns the volume. Only an
        // immutable snapshot and text cross the worker boundary.
        destination.commit(unsafe { &mut *self.k.fs }, text)
    }

    #[cfg(feature = "test-win-input")]
    fn win_input_approved(&mut self, window: u64, sequence: u64) {
        self.win_input.approve(window, sequence, now_s());
    }

    #[cfg(feature = "test-win-input")]
    fn win_input_poll(&mut self, window: u64, sequence: u64) {
        self.win_input.poll(window, sequence);
    }

    #[cfg(feature = "test-win-input")]
    fn win_input_drawn(&mut self, window: u64, sequence: u64) {
        self.win_input.drawn(window, sequence, now_s());
    }

    fn compat_run(&mut self, task: orbita_compat::Task)
        -> orbita_ui::system::ThumbnailRequest<Result<orbita_compat::Output, orbita_compat::Error>>
    {
        #[cfg(feature = "test-win-input")]
        let begin = now_s();
        let result = crate::abi::foreign::reviewed(&task);
        #[cfg(feature = "test-win-input")]
        self.win_input.complete(begin, now_s(), result.as_ref().is_ok_and(|out| {
            out.code == 0 && out.instructions == 0 && out.stderr.is_empty() && !out.stdout.is_empty()
        }));
        orbita_ui::system::ThumbnailRequest::Ready(Some(result))
    }

    fn program_status(&mut self, status: u32) {
        // SAFETY: only the GUI thread touches the shell during presentation.
        unsafe { (*self.k.env).set_last_status(status) }
    }

    fn android_uptime_ms(&self) -> Option<u64> {
        android_uptime_ns().map(|ns| ns / 1_000_000)
    }

    fn android_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        // SAFETY: only the GUI thread can access this volume during a frame.
        orbita_apk::storage::catalog(unsafe { &*self.k.fs })
    }

    fn android_shortcut(&mut self, id: &str, tag: &str) -> Result<orbita_apk::Shortcut, orbita_apk::Error> {
        // SAFETY: the volume is borrowed only on its owning GUI thread.
        // The returned label and optional PNG are owned values.
        orbita_apk::storage::shortcut(unsafe { &*self.k.fs }, id, tag)
    }

    fn android_preview(&mut self, path: &str) -> Result<orbita_apk::Preview, orbita_apk::Error> {
        #[cfg(all(feature = "phone", feature = "test-android-bootstrap"))]
        println!("APK v2 start ms={:?} workers={}", self.android_uptime_ms(),
            orbita_arch_x86_64::smp_ap::online_workers());
        #[cfg(all(feature = "phone", feature = "test-android-bootstrap"))]
        let lookup = self.android_uptime_ms();
        // SAFETY: the GUI thread exclusively borrows its volume for this call.
        // Only the checked immutable snapshot leaves this call.
        let result = orbita_apk::storage::preview(unsafe { &*self.k.fs }, path);
        #[cfg(all(feature = "phone", feature = "test-android-bootstrap"))]
        if let Ok(card) = &result {
            println!("APK input lookup start={:?} end={:?} size={}", lookup, self.android_uptime_ms(), card.size());
        }
        result
    }

    #[cfg(feature = "phone")]
    fn android_stream_catalog(&mut self) -> Result<Vec<String>, orbita_apk::Error> {
        // SAFETY: only the GUI thread may read its active volume here.
        orbita_apk::storage::stream_catalog(unsafe { &mut *self.k.fs })
    }
    #[cfg(feature = "phone")]
    fn android_stream_review(
        &mut self, path: &str, preview: &mut orbita_apk::Preview,
    ) -> Result<Option<orbita_apk::storage::StreamReview>, orbita_apk::Error> {
        // SAFETY: the GUI owns the active volume and disk mirror.
        if cfg!(feature = "live-usb") || unsafe { (*self.k.disk).is_none() } {
            return Ok(None);
        }
        // SAFETY: the card receives revocation checks, never the volume.
        let result = orbita_apk::storage::stream_review(unsafe { &mut *self.k.fs }, path, preview);
        #[cfg(feature = "test-android-bootstrap")]
        println!("APK v2 finish ms={:?} size={} accepted={}", self.android_uptime_ms(),
            preview.size(), matches!(&result, Ok(Some(_))));
        #[cfg(feature = "test-android-bootstrap")]
        if matches!(&result, Ok(Some(_))) {
            println!("APK input verified ms={:?}", self.android_uptime_ms());
        }
        result
    }
    #[cfg(feature = "phone")]
    fn android_stream_scan(&mut self, card: &mut orbita_apk::Preview)
        -> Result<orbita_ui::system::ThumbnailRequest<orbita_apk::PreviewScan>, orbita_apk::Error>
    {
        apk_scan::submit(card)
    }
    #[cfg(feature = "phone")]
    fn android_stream_verify(
        &mut self, review: &mut Option<alloc::boxed::Box<orbita_apk::storage::StreamReview>>,
        allow_inline: bool,
    ) -> orbita_ui::system::ThumbnailRequest<Result<alloc::boxed::Box<orbita_apk::storage::StreamReview>, orbita_apk::Error>> {
        // A worker receives only revocable read access to the selected
        // version. The GUI checks ownership again before publication.
        thumbnails::schedule_revocable("APK DEX", review, allow_inline, |mut r, cancelled| {
            Some(r.verify_dex_until_cancelled(cancelled).map(|()| r))
        })
    }

    #[cfg(feature = "phone")]
    fn android_stream_apply(
        &mut self, review: &mut orbita_apk::storage::StreamReview,
        action: orbita_apk::storage::StreamAction, _started_ms: Option<u64>,
        zone: orbita_apk::TimeZone,
    ) -> Result<Option<orbita_apk::storage::StreamStop>, orbita_apk::Error> {
        // SAFETY: keep the ordinary installation policy even on a cached card.
        if cfg!(feature = "live-usb") || unsafe { (*self.k.disk).is_none() } {
            return Err(orbita_apk::Error::Storage);
        }
        // SAFETY: source code receives no filesystem reference. The GUI
        // exclusively owns the volume throughout this synchronous action.
        let result = review.apply_with_zone(unsafe { &mut *self.k.fs }, action, zone);
        #[cfg(feature = "test-android-bootstrap")]
        {
            let elapsed = _started_ms.zip(self.android_uptime_ms()).and_then(|(a, b)| b.checked_sub(a));
            if matches!(action, orbita_apk::storage::StreamAction::Install)
                && matches!(&result, Ok(None)) && let Some(io) = review.installed_reads()
            {
                println!("APK input linked source_calls={} source_bytes={} page_calls={} page_bytes={} selected={}",
                    io.verification_calls, io.verification_bytes, io.page_calls, io.page_bytes, io.selected_bytes);
            }
            println!("APK stream {action:?} elapsed_ms={elapsed:?} result={result:?}");
        }
        result
    }

    fn android_snapshot(&mut self, path: &str) -> Result<alloc::sync::Arc<Vec<u8>>, orbita_apk::Error> {
        // SAFETY: only the owned snapshot leaves this synchronous call.
        orbita_apk::storage::snapshot(unsafe { &*self.k.fs }, path)
    }

    fn android_review(&mut self, source: alloc::sync::Arc<Vec<u8>>)
        -> orbita_ui::system::ThumbnailRequest<Result<orbita_apk::Package, orbita_apk::Error>>
    {
        thumbnails::schedule("android", || Some(source), |bytes| {
            Some(orbita_apk::Package::inspect_snapshot(bytes))
        })
    }

    fn android_apply(&mut self, op: orbita_apk::Operation, package: &orbita_apk::Package)
        -> Result<(), orbita_apk::Error>
    {
        // SAFETY: neither the disk mirror nor native code runs during this call.
        if op != orbita_apk::Operation::Check
            && (cfg!(feature = "live-usb") || unsafe { (*self.k.disk).is_none() }) {
            return Err(orbita_apk::Error::Storage);
        }
        // SAFETY: the GUI owns the volume. APK code receives no host references.
        orbita_apk::storage::apply(unsafe { &mut *self.k.fs }, op, package)
    }

    fn android_preferences(&mut self, package: &orbita_apk::Package)
        -> Result<orbita_apk::Preferences, orbita_apk::Error>
    {
        // SAFETY: the GUI owns this volume throughout the snapshot operation.
        orbita_apk::storage::preferences(unsafe { &*self.k.fs }, package)
    }

    fn android_save(&mut self, activity: &mut orbita_apk::Activity)
        -> Result<(), orbita_apk::Error>
    {
        // SAFETY: only the GUI can access the mirror and RAM volume during a frame.
        if cfg!(feature = "live-usb") || unsafe { (*self.k.disk).is_none() } {
            return Err(orbita_apk::Error::Storage);
        }
        // SAFETY: no DEX runs and no reference escapes the synchronous commit.
        orbita_apk::storage::save_preferences(unsafe { &mut *self.k.fs }, activity)
    }

    fn inspect_package(&self, bytes: &[u8]) -> Result<(String,String),String> {
        use orbita_fs::diskfs::manual_packages::{MAX_IMAGE_BYTES,PackageName};
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES { return Err("Invalid package length".into()); }
        let binary = orbita_process::OrbExec::parse(bytes).map_err(|_| "Invalid ORBEXEC")?;
        let name = binary.manifest().get("name").filter(|n| PackageName::parse(n).is_some())
            .ok_or("Invalid package name")?;
        if binary.requires_root() || binary.payload().is_empty() {
            return Err("Root packages and empty images cannot be installed".into());
        }
        let version = binary.manifest().get("version").filter(|v| v.len()<=32 && !v.chars().any(char::is_control))
            .map_or("—",String::as_str);
        Ok((name.clone(),version.into()))
    }

    fn install_file(&mut self, bytes: Vec<u8>) -> Result<String,String> {
        use orbita_fs::diskfs::manual_packages::{ManualPackageStore,PackageName};
        if cfg!(feature = "live-usb") { return Err("Live USB".into()); }
        // Apply the same rule to direct downloads and local packages.
        // SAFETY: no mutable environment borrow during this GUI call.
        if !unsafe { (*self.k.env).can_administer() } {
            return Err(String::from("pkg: administrator required"));
        }
        let (name,_) = self.inspect_package(&bytes)?;
        let key = PackageName::parse(&name).ok_or("Invalid package name")?;
        // SAFETY: the desktop owns the volume throughout this synchronous handoff.
        let (fs,disk,_) = unsafe { &mut *self.k.disk }.as_mut().ok_or("No system volume")?;
        ManualPackageStore::new(fs,disk).begin_install(key,bytes)
            .map_err(|e| format!("pkg install: {e:?}"))?;
        println!("Orbita OS: pkg install started {name}");
        Ok(name)
    }

    fn installed_apps(&mut self) -> Option<Vec<String>> {
        if cfg!(feature = "live-usb") {return None;}
        // SAFETY: the single GUI loop is the only user of the volume here.
        let (fs,disk,_) = unsafe { &mut *self.k.disk }.as_mut()?;
        Some(orbita_fs::diskfs::manual_packages::ManualPackageStore::new(fs,disk).names())
    }

    fn poll_install(&mut self, cancel: bool) -> Result<u8, String> {
        use orbita_fs::diskfs::manual_packages::{ManualPackageStore, Progress};
        // SAFETY: a single GUI loop services the same mounted volume between frames.
        let (fs, disk, _) = unsafe { &mut *self.k.disk }.as_mut()
            .ok_or_else(|| String::from("system volume unavailable"))?;
        let mut store = ManualPackageStore::new(fs, disk);
        let result = if cancel {
            if store.cancel_install() { Err(String::from("Отменено")) }
            else { Err(String::from("Не удалось освободить место")) }
        } else {
            match store.poll_install(8) {
                Ok(Progress::Writing(percent)) => return Ok(percent),
                Ok(Progress::Installed) => Ok(100),
                Err(e) => Err(format!("pkg install: {e:?}")),
            }
        };
        println!("Orbita OS: pkg install finished {result:?}");
        unsafe { (*self.k.env).set_last_status(if cancel { 130 } else { u32::from(result.is_err()) }) };
        result
    }

    fn cwd(&self) -> String {
        unsafe { String::from((*self.k.env).cwd()) }
    }

    fn fs_revision(&self) -> Option<u64> { Some(unsafe { (*self.k.fs).revision() }) }

    fn file_stamp(&self,path:&str) -> Option<(u64,u64)> {
        let meta=unsafe { (*self.k.fs).stat_path_nofollow(path).ok()? };
        Some((meta.inode.0,meta.generation))
    }

    fn file_snapshot(&self, path: &str) -> Option<orbita_ui::system::FileSnapshot> {
        // SAFETY: only the UI owner accesses the volume. No borrow leaves this call.
        orbita_ui::system::FileSnapshot::select(unsafe { &*self.k.fs }, path)
    }

    fn share_snapshot(&self, path: &str) -> Option<orbita_ui::system::FileSnapshot> {
        // SAFETY: the UI owner reads metadata synchronously. No volume reference escapes.
        orbita_ui::system::FileSnapshot::share(unsafe { &*self.k.fs }, path)
    }

    fn pin_shared_file(&mut self, path: &str, snapshot: orbita_ui::system::FileSnapshot)
        -> Option<alloc::sync::Arc<Vec<u8>>>
    {
        // SAFETY: the GUI owns the shell and volume during this callback.
        // No reference escapes. The caller retains only the immutable bytes.
        let uid = unsafe { &*self.k.env }.login_uid().unwrap_or(1000);
        snapshot.pin_shared(unsafe { &mut *self.k.fs }, uid, path)
    }

    fn copy_file_chunk(&self, path: &str, snapshot: orbita_ui::system::FileSnapshot,
        dest: &mut Vec<u8>, maximum: usize) -> bool {
        // SAFETY: the GUI copies a bounded slice into a separate owned buffer.
        snapshot.append(unsafe { &*self.k.fs }, path, dest, maximum)
    }

    fn thumbnail(&mut self, path:&str) -> orbita_ui::system::ThumbnailRequest {
        let name = String::from(path);
        thumbnails::schedule("thumbnail",
            || self.read_limited(path, orbita_ui::gfx::bitmap::photos::MAX_FILE),
            move |bytes| orbita_ui::system::decode_file_thumbnail(&name, &bytes))
    }

    fn photo(&mut self, task: orbita_ui::gfx::bitmap::photos::Task)
        -> orbita_ui::system::ThumbnailRequest<orbita_ui::gfx::bitmap::photos::Output>
    {
        thumbnails::schedule("photo", || task.snapshot(self), |work| work.run())
    }

    fn photo_work(&mut self, job: &mut Option<orbita_ui::gfx::bitmap::photos::Work>)
        -> orbita_ui::system::ThumbnailRequest<orbita_ui::gfx::bitmap::photos::Output>
    {
        thumbnails::schedule_owned("photo", job, |work| work.run())
    }

    fn video(&mut self, job: &mut Option<orbita_ui::apps::video::DecodeJob>)
        -> orbita_ui::system::ThumbnailRequest<orbita_ui::apps::video::DecodeReply>
    {
        thumbnails::schedule_owned("video", job, |work| Some(work.run()))
    }

    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        let fs = unsafe { &mut *self.k.fs };
        let listing = fs.list_path(path).map_err(|e| format!("{e:?}"))?;
        let mut v: Vec<DirEntry> = listing
            .entries
            .into_iter()
            .filter(|e| !e.name.starts_with('.'))
            .map(|e| DirEntry { is_dir: e.metadata.is_directory(), size: e.metadata.size_bytes, name: e.name })
            .collect();
        v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
        Ok(v)
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        #[cfg(feature="test-kit")]
        // SAFETY: the foreground GUI thread has exclusive access to the
        // volume here. No second NIC poll, bus scan or disk I/O is started.
        if let Some(bytes)=unsafe { crate::test_kit::current(path,&mut *self.k.fs,(*self.k.nic).as_ref()) } {
            return Ok(bytes);
        }
        unsafe { (*self.k.fs).read_file_path(path).map_err(|e| format!("{e:?}")) }
    }

    fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        #[cfg(feature="test-kit")]
        if matches!(path,"/proc/hardware.txt"|"/proc/usb.txt") {
            return self.read_file(path).and_then(|bytes|if bytes.len()<=limit {Ok(Some(bytes))} else {Err(String::from("Report exceeds read limit"))});
        }
        match unsafe { &*self.k.fs }.metadata_literal_file(path) {
            Err(orbita_fs::FsError::NotFound) => Ok(None),
            Ok(meta) if meta.is_file() && meta.size_bytes <= limit as u64 => self.read_file(path).map(Some),
            _ => Err(String::from("Cannot safely update file")),
        }
    }

    fn read_limited(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
        #[cfg(feature="test-kit")]
        if matches!(path,"/proc/hardware.txt"|"/proc/usb.txt") {
            return self.read_optional(path,limit).ok().flatten();
        }
        let meta = unsafe { (*self.k.fs).stat_path(path).ok()? };
        if meta.is_directory() || meta.size_bytes > limit as u64 { return None; }
        self.read_file(path).ok()
    }

    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let fs = unsafe { &mut *self.k.fs };
        fs.replace_file_path(path, data).map_err(|e| format!("{e:?}"))
    }

    fn write_new(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        // SAFETY: same foreground RAM volume ownership as write_file above.
        let fs = unsafe { &mut *self.k.fs };
        fs.create_file_owned_exclusive(path, data).map_err(|e| format!("{e:?}"))
    }

    fn remove(&mut self, path: &str) -> Result<(), String> {
        unsafe { (*self.k.fs).remove_path(path).map_err(|e| format!("{e:?}")) }
    }

    fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        unsafe { (*self.k.fs).rename_path(old, new).map_err(|e| format!("{e:?}")) }
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        unsafe { (*self.k.fs).create_dir_all(path).map_err(|e| format!("{e:?}")) }
    }

    fn disk_usage(&mut self) -> (u64, u64) {
        let s = unsafe { (*self.k.fs).space_stats() };
        (s.total_bytes().saturating_sub(s.available_bytes()), s.total_bytes())
    }

    fn clock(&self) -> Option<WallClock> {
        read_rtc()
    }

    #[cfg(feature = "web-online-trace")]
    fn web_script_clock(&self) -> Option<fn() -> u64> {
        Some(|| (now_s() * 1_000_000.) as u64)
    }

    #[cfg(feature = "web-online-trace")]
    fn web_script_cost(&self, document: u64, calls: [u32; 8], us: [u64; 8]) {
        // Serial output belongs to the GUI thread, after script completion.
        let [a, b, c, d, e, f, g, h] = calls;
        let [i, j, k, l, m, n, o, p] = us;
        orbita_std::println!(
            "web-online: js-cost {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p
        );
    }

    #[cfg(feature = "web-v8-wait")]
    fn web_callback_waits(&self, document: u64, counts: [u64; 10]) {
        let [url, css, entropy, canvas, short, pickup, answer, longest, early, inline] = counts;
        let mode = if cfg!(feature = "v8-inline-url") { 2 } else { u8::from(cfg!(feature = "v8-callbacks")) };
        orbita_std::println!(
            "web-online: js-wait {} {} {} {} {} {} {} {} {} {} {} {}",
            document, mode, url, css, entropy, canvas, short, pickup, answer, longest, early, inline
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_script_errors(&self, document: u64, counts: [u32; 6]) {
        let [tag_limit, byte_limit, unavailable, submitted, dom_errors, v8_exceptions] = counts;
        orbita_std::println!(
            "web-online: js-errors {} {} {} {} {} {} {}",
            document, tag_limit, byte_limit, unavailable, submitted, dom_errors, v8_exceptions
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_exception_kinds(&self, document: u64, counts: [u32; 7]) {
        let [compile, module, reference, ty, range, syntax, other] = counts;
        orbita_std::println!(
            "web-online: js-kinds {} {} {} {} {} {} {} {}",
            document, compile, module, reference, ty, range, syntax, other
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_missing_scripts(&self, document: u64, counts: [u32; 7]) {
        let [limit, policy, integrity, transport, http, body, other] = counts;
        orbita_std::println!(
            "web-online: js-missing {} {} {} {} {} {} {} {}",
            document, limit, policy, integrity, transport, http, body, other
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_reference_globals(&self, document: u64, mask: u64) {
        orbita_std::println!("web-online: js-globals {} {}", document, mask);
    }
    #[cfg(feature = "web-online-trace")]
    fn web_api_clues(&self, document: u64, codes: [u32; 2]) {
        orbita_std::println!("web-online: js-api {} {} {}", document, codes[0], codes[1]);
    }
    #[cfg(feature = "web-online-trace")]
    fn web_api_sources(&self, document: u64, sources: [u8; 2]) {
        orbita_std::println!("web-online: js-source {} {} {}", document, sources[0], sources[1]);
    }
    #[cfg(feature = "web-online-trace")]
    fn web_api_receiver(&self, document: u64, receiver: u8) {
        orbita_std::println!("web-online: js-receiver {} {}", document, receiver);
    }
    #[cfg(feature = "web-online-trace")]
    fn web_api_misses(&self, document: u64, codes: [u16; 4]) {
        let [a, b, c, d] = codes;
        orbita_std::println!("web-online: js-candidates {} {} {} {} {}", document, a, b, c, d);
    }
    #[cfg(feature = "web-online-trace")]
    fn web_prototype_site(&self, document: u64, codes: [u16; 4]) {
        let [access, binding, stop, member] = codes;
        orbita_std::println!(
            "web-online: js-prototype-site {} {} {} {} {}", document, access, binding, stop, member
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_v8_group(&self, document: u64, group: u64) {
        orbita_std::println!("web-online: v8-group {} {}", document, group);
    }

    #[cfg(feature = "web-online-trace")]
    fn web_scripts(&self, document: u64, finished: bool, errors: u32) {
        let us = (now_s() * 1_000_000.) as u64;
        let status = if finished { "published" } else { "failed" };
        orbita_std::println!("web-online: scripts {} {} {} {}", us, document, status, errors);
    }

    #[cfg(feature = "web-request-profile")]
    fn web_late_kinds(&self, document: u64, counts: [u32; 18]) {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r] = counts;
        orbita_std::println!(
            "web-online: js-late-kinds {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_late_dom(&self, document: u64, counts: [u32; 20]) {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t] = counts;
        orbita_std::println!(
            "web-online: js-dom {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_late_scripts(&self, document: u64, counts: [u32; 10]) {
        let [elements, full, slots, requests, inline, body, prepared, submitted, dom, exceptions] = counts;
        orbita_std::println!(
            "web-online: js-late {} {} {} {} {} {} {} {} {} {} {}",
            document, elements, full, slots, requests, inline, body, prepared, submitted, dom, exceptions
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_assets(&self, document: u64, counts: [u32; 16]) {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = counts;
        orbita_std::println!(
            "web-online: assets {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_page(&self, document: u64, state: &'static str, counts: [u32; 8]) {
        let us = (now_s() * 1_000_000.) as u64;
        let [nodes, boxes, sheets, requests, reserved, failures, imports, errors] = counts;
        orbita_std::println!(
            "web-online: page {} {} {} {} {} {} {} {} {} {} {}",
            us, document, state, nodes, boxes, sheets, requests, reserved, failures, imports, errors
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_media(&self, document: u64, counts: [u32; 10]) {
        let [videos, selected, blobs, opens, appends, rejected, quota, decode, attached, indexed] = counts;
        orbita_std::println!(
            "web-online: media {} {} {} {} {} {} {} {} {} {} {}",
            document, videos, selected, blobs, opens, appends, rejected, quota, decode, attached, indexed
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_playback(&self, document: u64, counts: [u32; 16]) {
        let [file_ok, file_no, mse_ok, mse_no, decode_ok, decode_no, sources, existing,
            unavailable, gesture, loading, requests, commands, denied, deferred, surface] = counts;
        orbita_std::println!(
            "web-online: playback {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, file_ok, file_no, mse_ok, mse_no, decode_ok, decode_no, sources, existing,
            unavailable, gesture, loading, requests, commands, denied, deferred, surface
        );
    }

    #[cfg(feature = "web-request-profile")]
    fn web_request_profile(&self, document: u64, counts: [u32; 29]) {
        let [fetch, xhr, request, policy, method, header, mime, body, size, limit,
            reused, queued, open, state, load, error, message, ready, other, malformed,
            get, post, local, cross, submit, destination, cancelled, budget, busy] = counts;
        orbita_std::println!(
            "web-online: requests-profile {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, fetch, xhr, request, policy, method, header, mime, body, size, limit,
            reused, queued, open, state, load, error, message, ready, other, malformed,
            get, post, local, cross, submit, destination, cancelled, budget, busy
        );
    }

    #[cfg(feature = "web-request-profile")]
    fn web_codec_refusals(&self, document: u64, reasons: u16) {
        orbita_std::println!("web-online: codec-refusals {} {}", document, reasons);
    }

    #[cfg(feature = "web-request-profile")]
    fn web_request_refusals(&self, document: u64, reasons: u8) {
        orbita_std::println!("web-online: request-refusals {} {}", document, reasons);
    }

    #[cfg(feature = "web-request-profile")]
    fn web_first_header_refusal(&self, document: u64, code: u8) {
        orbita_std::println!("web-online: request-first-header {} {}", document, code);
    }

    #[cfg(feature = "web-request-profile")]
    fn web_post_outcomes(&self, document: u64, counts: [u32; 5]) {
        let [ok, other, body, policy, transport] = counts;
        orbita_std::println!(
            "web-online: post-outcomes {} {} {} {} {} {}",
            document,
            ok,
            other,
            body,
            policy,
            transport
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_decoder(&self, document: u64, counts: [u32; 13]) {
        let [target, keys, accepted, live, loaded, started, playing, waiting, error,
            submitted, run, media, wall] = counts;
        orbita_std::println!(
            "web-online: decoder {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            document, target, keys, accepted, live, loaded, started, playing, waiting, error,
            submitted, run, media, wall
        );
    }

    #[cfg(feature = "web-online-trace")]
    fn web_video(&self, scope: u64, frames: u32, pts_us: u64, dropped: u32) {
        // Keep serial I/O small at high rates. The first two submissions
        // distinguish the initially decoded picture from a running movie.
        if frames <= 2 || frames % 10 == 0 {
            let us = (now_s() * 1_000_000.) as u64;
            orbita_std::println!("web-online: video {} {} {} {} {}", us, scope, frames, pts_us, dropped);
        }
    }

    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    fn wss_open(
        &mut self, url: &str, document: &str, client: orbita_ui::system::HttpClient,
        protocols: &[String],
    ) -> Result<u64, String> {
        // SAFETY: same exclusive GUI ownership as http_browser.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        net.wss_open(url, document, client, protocols, crate::hosts::fetch_dns(fs))
            .map_err(String::from)
    }

    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    fn wss_send(&mut self, ticket: u64, message: orbita_ui::system::WebSocketSend<'_>) -> Result<(), String> {
        // SAFETY: the GUI owns the stack throughout this call.
        unsafe { (&mut *self.k.net).wss_send(ticket, message) }.map_err(String::from)
    }

    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    fn wss_poll(&mut self, ticket: u64) -> Result<Option<orbita_ui::system::WebSocketEvent>, String> {
        // SAFETY: no overlapping network borrow during an app frame.
        unsafe { (&mut *self.k.net).wss_poll(ticket) }.map_err(String::from)
    }

    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    fn wss_cancel(&mut self, ticket: u64) {
        // SAFETY: same exclusive GUI ownership as http_cancel.
        unsafe { (&mut *self.k.net).wss_cancel(ticket); }
    }

    fn http_browser(
        &mut self,
        url: &str,
        client: orbita_ui::system::HttpClient,
        request: orbita_ui::system::HttpRequest<'_>,
    ) -> Result<u64, String> {
        // SAFETY: same single-owner GUI network and volume access as http_start.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        #[cfg(feature = "web-online-trace")]
        net.set_download_observer(|ticket, phase, bytes| {
            let us = (now_s() * 1_000_000.0) as u64;
            orbita_std::println!("web-online: timing {} {} {} {}", ticket, phase, us, bytes);
        });
        let result = net.fetch_browser(url, client, request, crate::hosts::fetch_dns(fs));
        #[cfg(feature = "web-online-trace")]
        if let Ok(ticket) = &result
            && let Some(origin) = url.strip_prefix("https://")
            && let Some(name) = origin.split(['/', '?', '#']).next()
            && name.len() <= 253
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        {
            orbita_std::println!("web-online: start {} {}", ticket, name);
        }
        result.map_err(String::from)
    }

    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        // SAFETY: the single GUI loop owns the volume and stack for this call.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        let dns = crate::hosts::fetch_dns(fs);
        net.fetch_start(url, dns).map_err(String::from)
    }

    fn http_measure(&mut self, url: &str) -> Result<u64, String> {
        // SAFETY: the same GUI loop owns the filesystem and network stack.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        net.fetch_measure(url, crate::hosts::fetch_dns(fs)).map_err(String::from)
    }

    fn http_measure_poll(&mut self, ticket: u64) -> Result<orbita_ui::system::MeasureProgress, String> {
        // SAFETY: the GUI loop is the only consumer of this transfer ticket.
        let result = unsafe { &mut *self.k.net }.fetch_measure_poll(ticket);
        #[cfg(feature = "test-kit")]
        match result {
            Ok(orbita_ui::system::MeasureProgress::Complete(sample)) => {
                if let Some(rate) = sample.mean_kbps() {
                    orbita_std::println!("speedtest: ticket={ticket} bytes={} ms={} first_ms={} kbit_s={rate}",
                        sample.bytes, sample.elapsed_ms, sample.first_body_ms);
                }
            }
            Err(_) => orbita_std::println!("speedtest: failed ticket={ticket}"),
            _ => {}
        }
        result.map_err(String::from)
    }

    fn http_resource(&mut self, url: &str, document: &str) -> Result<u64, String> {
        // SAFETY: same single-owner network access as the navigation path.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        let dns = crate::hosts::fetch_dns(fs);
        net.fetch_resource(url, document, dns).map_err(String::from)
    }

    fn http_asset(&mut self, url: &str, document: &str, group: u64) -> Result<u64, String> {
        // SAFETY: single GUI loop, as for the nonpersistent resource path.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        net.fetch_asset(url, document, crate::hosts::fetch_dns(fs), group).map_err(String::from)
    }

    fn http_close_assets(&mut self, group: u64) {
        // SAFETY: main-thread GUI teardown owns network access.
        unsafe { (&mut *self.k.net).fetch_close_assets(group); }
    }

    fn http_anonymous(&mut self, url: &str, document: &str) -> Result<u64, String> {
        // SAFETY: same single-owner access as navigation. The transport
        // constructs the Origin header and authenticates each response.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        let dns = crate::hosts::fetch_dns(fs);
        net.fetch_anonymous(url, document, dns).map_err(String::from)
    }

    fn http_range(&mut self, url: &str, document: &str, range: orbita_ui::system::HttpRange, anonymous: bool) -> Result<u64, String> {
        // SAFETY: same owner as http_resource. The network stack validates
        // origin, redirects and response framing before publishing any bytes.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        net.fetch_range(url, document, crate::hosts::fetch_dns(fs), range, anonymous).map_err(String::from)
    }

    fn http_post(&mut self, url: &str, document: &str, body: orbita_ui::system::HttpPost) -> Result<u64, String> {
        // SAFETY: the GUI owns the network stack for this call. The body
        // is delivered exclusively to the origin-checked HTTP client.
        let (fs, net) = unsafe { (&mut *self.k.fs, &mut *self.k.net) };
        let dns = crate::hosts::fetch_dns(fs);
        net.fetch_post(url, document, dns, body).map_err(String::from)
    }

    fn script_worker(
        &mut self,
        run: Box<dyn FnOnce() + Send>,
    ) -> Option<Box<dyn orbita_ui::system::ThumbnailTicket<()>>> {
        thumbnails::script(run)
    }
    fn web_job(&mut self, run: Box<dyn FnOnce(bool) + Send>) -> orbita_ui::system::ThumbnailRequest<()> {
        let worker = orbita_arch_x86_64::smp_ap::online_workers() != 0;
        thumbnails::schedule("web", || Some(run), move |run| {
            run(worker);
            Some(())
        })
    }

    fn http_resource_slots(&self) -> usize {
        // SAFETY: only the GUI owns this stack while dispatching requests.
        unsafe { (&*self.k.net).fetch_resource_slots() }
    }

    fn http_downloading(&self, ticket: u64) -> bool {
        // SAFETY: the GUI owns the stack. This read ends before the next poll.
        unsafe { (&*self.k.net).fetch_downloading(ticket) }
    }

    fn http_poll(&mut self, ticket: u64) -> Result<orbita_ui::system::HttpProgress, String> {
        use orbita_net::stack::FetchProgress;
        use orbita_ui::system::HttpProgress;
        // SAFETY: no overlapping network borrow during an app frame.
        let net = unsafe { &mut *self.k.net };
        let result = net.fetch_poll(ticket);
        #[cfg(feature = "web-online-trace")]
        match &result {
            Ok(FetchProgress::Complete { url, status, content_type, body, .. }) => {
                let origin = url.strip_prefix("https://").unwrap_or("");
                let name = origin.split(['/', '?', '#']).next().unwrap_or("");
                let mime = content_type.split(';').next().unwrap_or("");
                if name.len() <= 253 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                    && mime.len() <= 96 && mime.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.-+".contains(&b))
                {
                    orbita_std::println!("web-online: done {} {} {} {} {}", ticket, status, body.len(), name, mime);
                }
            }
            Err(message) => {
                let category = orbita_ui::apps::browser::transport_category(message);
                orbita_std::println!("web-online: error {} {}", ticket, category);
            }
            _ => {}
        }
        Ok(match result? {
            FetchProgress::Receiving { received, total } => HttpProgress::Receiving { received, total },
            FetchProgress::Complete { url, status, content_type, wire_length, content_range, body, .. } => {
                HttpProgress::Complete { url, status, content_type, wire_length, content_range, body }
            }
        })
    }

    fn http_cancel(&mut self, ticket: u64) {
        // SAFETY: same GUI ownership contract as http_poll.
        unsafe { (&mut *self.k.net).fetch_cancel(ticket); }
    }

    fn wired_link(&self) -> bool {
        // SAFETY: the stack is owned by the GUI loop.
        let net = unsafe { &*self.k.net };
        net.interfaces.iter().any(|i| i.kind == orbita_net::InterfaceKind::Ethernet && i.up)
    }

    fn android_network(&self) -> Option<orbita_apk::Network> {
        // SAFETY: GUI owns the network stack for this frame. Only a
        // copy of the active transport kind will leave this function.
        let net = unsafe { &*self.k.net };
        match net.default_transport()? {
            orbita_net::InterfaceKind::Ethernet => Some(orbita_apk::Network::Ethernet),
            orbita_net::InterfaceKind::Tunnel => Some(orbita_apk::Network::Vpn),
            orbita_net::InterfaceKind::Loopback => None,
        }
    }

    fn vpn(&mut self, _: orbita_ui::system::vpn::Access)
        -> Option<&mut dyn orbita_ui::system::vpn::Service> {
        Some(self)
    }

    fn ethernet(&self) -> Option<orbita_ui::system::EthernetInfo> {
        // SAFETY: the stack is owned by the GUI loop. This returns only a copy.
        let net = unsafe { &*self.k.net };
        let iface = net.interfaces.iter().find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)?;
        let ipv6 = iface.ipv6_global.map(|(ip, prefix)| format!("{ip}/{prefix}"))
            .or_else(|| iface.link_local.map(|ip| format!("{ip}/64")));
        Some(orbita_ui::system::EthernetInfo {
            device: iface.name.clone(),
            up: iface.up,
            mac: iface.mac.text(),
            address: (iface.address.0 != [0;4]).then(|| format!("{}/{}", iface.address.text(),iface.prefix)),
            gateway: iface.gateway.map(|ip|ip.text()),
            dns: iface.ipv4_dns.first().map(|ip|ip.text()),
            dhcp: net.dhcp_bound,
            ipv6,
        })
    }

    fn ethernet_up(&self) -> Option<bool> {
        // SAFETY: the BSP owns KernelRefs for this frame. Read the stack
        // snapshot only, without touching the device or polling the NIC.
        let net = unsafe { &*self.k.net };
        net.interfaces.iter().find(|i| i.kind == orbita_net::InterfaceKind::Ethernet).map(|i| i.up)
    }

    fn network(&self) -> String {
        let net = unsafe { &*self.k.net };
        let iface = net
            .interfaces
            .iter()
            .find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)
            .map(|i| i.summary())
            .unwrap_or_default();
        if iface.is_empty() { String::from("нет сети") } else { iface }
    }
}

/// Создаёт домашнюю папку пользователя, если её ещё нет.
///
/// `/home` синхронизируется на диск OrbitaFS (см. `disk::SYNCED_TREES`), но
/// пустые каталоги при синхронизации не сохраняются — поэтому в каждой
/// папке лежит скрытый `.keep`. Существующие файлы не перезаписываются,
/// поэтому изменения пользователя переживают перезагрузку.
fn seed_home(fs: &mut MemoryVolume) {
    for (path, content) in orbita_ui::shell::SHELL_RESOURCES.into_iter().chain(orbita_ui::shell::APP_RESOURCES.iter().copied()) {
        if let Some((folder, _)) = path.rsplit_once('/') {
            let _ = fs.create_dir_all(folder);
        }
        if fs.read_file_path(path).is_err() {
            let _ = fs.create_file_path(path, content.as_bytes());
        }
    }
    // The system templates always follow the current image. The sample
    // files belong to the user and must stay deleted after the first login.
    const SEEDED:&str="/home/user/.orbita-home-v1";
    if fs.stat_path_nofollow(SEEDED).is_ok() { return; }
    let mut ready = true;
    for d in ["Проекты", "Документы", "Загрузки", "Изображения", "Рабочий стол"] {
        let dir = format!("/home/user/{d}");
        ready &= fs.create_dir_all(&dir).is_ok();
    }
    let files: [(&str, &[u8]); 6] = [
        ("/home/user/Alpine.png", orbita_ui::shell::Wallpaper::Alpine.source().expect("bundled Alpine image")),
        ("/home/user/Изображения/Globe.svg", include_bytes!("../../../assets/icons/lucide/globe.svg")),
        ("/home/user/Изображения/Orbita.ico", include_bytes!("../../../assets/icons/orbita.ico")),
        ("/home/user/readme.md", "# Orbita OS

Добро пожаловать. Файлы в /home сохраняются на диск.
".as_bytes()),
        ("/home/user/hello.sh", b"echo \"Orbita shell\"
for i in 1 2 3; do echo \"step $i\"; done
"),
        ("/home/user/Документы/план.txt", "1. Интерфейс на GPU
2. Приложения
3. Сохранение на диск
".as_bytes()),
    ];
    for (path, data) in files {
        if fs.stat_path_nofollow(path).is_err() {
            ready &= fs.create_file_path(path, data).is_ok();
        }
    }
    if ready { let _ = fs.create_file_path(SEEDED,b"1"); }
}

// ------------------------------------------------------------------ RTC

fn cmos(reg: u8) -> u8 {
    let mut idx = orbita_arch_x86_64::io::Port::<u8>::new(0x70);
    let mut data = orbita_arch_x86_64::io::Port::<u8>::new(0x71);
    unsafe {
        idx.write(reg);
        data.read()
    }
}

/// Одно снятие часов CMOS в UTC. QEMU по умолчанию использует
/// `-rtc base=utc`; `scripts/qemu-run.cmd` использует тот же режим.
/// Смещение выбирается оболочкой отдельно от системных часов.
#[derive(Clone, Copy, PartialEq, Eq)]
struct RtcDateTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

/// Снимает все поля RTC согласованно: ждёт (ограниченно) флаг
/// update-in-progress и раскодирует BCD/12-часовой режим.
fn rtc_snapshot() -> RtcDateTime {
    // Битый RTC не должен навсегда повесить системный вызов.
    for _ in 0..1_000_000 {
        if cmos(0x0A) & 0x80 == 0 {
            break;
        }
        core::hint::spin_loop();
    }
    rtc_registers()
}

fn rtc_registers() -> RtcDateTime {
    let register_b = cmos(0x0B);
    let bcd = register_b & 0x04 == 0;
    let conv = |v: u8| if bcd { (v & 0x0F) + (v >> 4) * 10 } else { v };
    let second = conv(cmos(0x00));
    let minute = conv(cmos(0x02));
    let hour_raw = cmos(0x04);
    let mut hour = conv(hour_raw & 0x7F);
    if register_b & 0x02 == 0 {
        // 12-часовой режим: бит 7 — PM, полночь хранится как 12.
        let pm = hour_raw & 0x80 != 0;
        hour = match (hour, pm) {
            (12, false) => 0,
            (12, true) => 12,
            (h, false) => h,
            (h, true) => h + 12,
        };
    }
    let day = conv(cmos(0x07));
    let month = conv(cmos(0x08));
    // Год без регистра века: соглашение прежнего кода — 2000–2099.
    let year = 2000 + conv(cmos(0x09)) as i32;
    RtcDateTime { year, month, day, hour, minute, second }
}

/// Читает RTC до двух совпавших подряд снимков, чтобы не вернуть
/// значение, пойманное посреди тика обновления. После ограниченного
/// числа попыток возвращает последний снимок.
fn read_rtc_datetime() -> RtcDateTime {
    let mut previous = rtc_snapshot();
    for _ in 0..8 {
        let current = rtc_snapshot();
        if current == previous {
            return current;
        }
        previous = current;
    }
    previous
}

/// Часы рабочего стола (день недели, день, месяц, часы и минуты).
fn read_rtc() -> Option<WallClock> {
    // The panel can reuse its last consistent date during an RTC update.
    // Do not make the display wait on UIP or loop over snapshots. System
    // time calls retain their independent bounded retry policy below.
    if cmos(0x0A) & 0x80 != 0 { return None; }
    let t = rtc_registers();
    if rtc_registers() != t || cmos(0x0A) & 0x80 != 0 { return None; }
    let month = t.month.max(1) as i32;
    let day = t.day.max(1) as i32;
    // День недели по алгоритму Сакамото (0 = воскресенье).
    let t_table = [0i32, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { t.year - 1 } else { t.year };
    let dow = (y + y / 4 - y / 100 + y / 400 + t_table[(month - 1) as usize % 12] + day) % 7;
    Some(WallClock { year: t.year, second: t.second, hour: t.hour, minute: t.minute, weekday: ((dow + 6) % 7) as u8, day: t.day, month: t.month })
}

/// Секунды Unix от часов CMOS или `None`, если поля RTC не образуют
/// допустимую календарную дату (или она раньше 1970 года).
///
/// QEMU по умолчанию считает RTC в UTC (`-rtc base=utc`); в smoke-запуске
/// `-rtc` не передаётся вовсе. При `-rtc base=localtime` значение следует
/// локальному времени хоста, как и часы рабочего стола.
pub(crate) fn unix_time() -> Option<u64> {
    let t = read_rtc_datetime();
    orbita_abi::unix_seconds_from_utc(t.year, t.month, t.day, t.hour, t.minute, t.second)
}

// ------------------------------------------------------------------ время

#[cfg(feature = "test-win-input")]
fn win_visible(desktop: &Desktop, id: u64) -> bool {
    // AppCx carries the application key. Desktop.focused holds the raw window id.
    !desktop.sign_in_active() && desktop.focused.is_some_and(|focused| {
        orbita_ui::shell::win_key(focused, 0) == id
            && desktop.windows.iter().any(|w| w.id == focused && !w.minimized && !w.closing)
    })
}

static TSC_HZ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Монотонное время в секундах по откалиброванному TSC.
pub(crate) fn now_s() -> f64 {
    let hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    if hz > 0.0 { rdtsc() as f64 / hz } else { 0.0 }
}

/// Shared by Android's SystemClock service and the main-thread queue.
pub(crate) fn android_uptime_ns() -> Option<u64> {
    let now = now_s();
    (now.is_finite() && now > 0.).then(|| (now * 1_000_000_000.) as u64)
}

/// Convert an interval read on a single CPU using the boot calibration.
pub(crate) fn tsc_ns(ticks: u64) -> u64 {
    let hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    if hz > 0.0 { (ticks as f64 * 1_000_000_000.0 / hz) as u64 } else { 0 }
}

pub(crate) fn init_clock() {
    // SAFETY: BSP boot, before other CPUs and audio can touch PIT channel two.
    let frequency = unsafe { orbita_arch_x86_64::tsc::calibrate() };
    TSC_HZ.store((frequency.hz as f64).to_bits(), core::sync::atomic::Ordering::Relaxed);
    println!("Orbita OS: clock source={:?} hz={}", frequency.source, frequency.hz);
}

fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

// ------------------------------------------------------------------ GPU

#[cfg(feature = "virgl-readback-smoke")]
#[derive(Default)]
struct ReadbackProbe {
    scene: u32,
    last: Option<(usize, [i32; 4])>,
    last_pointer: Option<[i32; 2]>,
    pointer_proofs: u8,
    disabled: bool,
}

#[cfg(feature = "virgl-readback-smoke")]
impl ReadbackProbe {
    fn inspect(&mut self, gpu: &mut VirtioGpu, ctx: u32, frame: &orbita_ui::gfx::Frame) {
        if self.disabled || self.scene == 0 {
            return;
        }
        let Some(photo) = frame.previews.iter().rev().find(|p| {
            p.card[2] >= 1000 && p.card[3] >= 500
                && frame.instances.get(p.position).is_some_and(|i| i.color0[3] >= 0.999)
        }) else { return };
        let key = (photo.identity, photo.card);
        if self.last == Some(key) {
            return;
        }
        self.last = Some(key);
        // These exact colors come from scripts/fixtures/servo/{servo.css,servo.js}.
        let markers = [0x101c34, 0x1b3154, 0x50bd79];
        match gpu.probe_scene(ctx, self.scene, frame.width, frame.height, markers) {
            Ok(info) => {
                let [bg, css, js] = info.counts;
                let (w, h) = photo.image.dimensions();
                println!("Orbita OS: virgl proof page={}x{} bg={bg} css={css} js={js} card={}x{} source={w}x{h}",
                    info.width, info.height, photo.card[2], photo.card[3]);
            }
            Err(error) => {
                self.disabled = true;
                println!("Orbita OS: virgl proof error {error}");
            }
        }
    }
}

/// Адаптер драйвера virtio-gpu к трейту рендерера.
struct VirglDevice {
    compositor: vulkan::Compositor,
    gpu: VirtioGpu,
    ctx: u32,
    frames_since_sync: u8,
    backing_upload_pending: bool,
    upload_drains: u64,
    throttle_drains: u64,
    pointer_frames: u64,
    #[cfg(feature = "virgl-readback-smoke")]
    probe: ReadbackProbe,
}

#[cfg(feature = "virgl-readback-smoke")]
impl VirglDevice {
    fn check_pointer(
        &mut self,
        renderer: &mut GpuRenderer,
        frame: &orbita_ui::gfx::Frame,
        atlas: &mut orbita_ui::gfx::text::Atlas,
        cursor: Option<usize>,
    ) {
        if self.probe.disabled || self.probe.scene == 0 || self.probe.pointer_proofs >= 3 {
            return;
        }
        let Some(command) = cursor.and_then(|i| frame.instances.get(i)) else {
            self.probe.last_pointer = None;
            return;
        };
        let point = [command.rect[0] as i32, command.rect[1] as i32];
        let previous = self.probe.last_pointer.replace(point);
        if !renderer.stats.pointer_only || previous.is_none_or(|old| old == point) {
            return;
        }
        // The extra render and both BGRA transfers exist in test builds
        // only. Reuse exactly the same recorded frame, including its cursor.
        let scene = self.probe.scene;
        let result = (|| {
            let restored = self.gpu.fixture_scene(self.ctx, scene, frame.width, frame.height)?;
            renderer.render(self, frame, atlas).map_err(|_| "reference")?;
            let full = self.gpu.fixture_scene(self.ctx, scene, frame.width, frame.height)?;
            if restored != full {
                return Err("pixel mismatch");
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.probe.pointer_proofs += 1;
                println!("Orbita OS: virgl pointer proof x={} y={} equal=true", point[0], point[1]);
            }
            Err(error) => {
                self.probe.disabled = true;
                println!("Orbita OS: virgl pointer proof error {error}");
            }
        }
    }
}

fn err<E: core::fmt::Debug>(e: E) -> String {
    format!("{e:?}")
}

impl GpuDevice for VirglDevice {
    fn compose(
        &mut self,
        target: u32,
        scene: orbita_virgl::renderer::compute::Scene<'_>,
    ) -> Result<orbita_virgl::renderer::compute::Outcome, String> {
        self.compute(target, scene)
    }
    fn create_resource(&mut self, d: ResourceDesc) -> Result<u32, String> {
        self.gpu
            .resource_create_3d(self.ctx, Resource3d { target: d.target, format: d.format, bind: d.bind, width: d.width, height: d.height })
            .map_err(err)
    }
    fn destroy_resource(&mut self, res: u32) -> Result<(), String> {
        let result = self.gpu.resource_unref(res);
        self.compositor.released(res, result.is_ok());
        result.map_err(err)
    }
    fn attach_backing(&mut self, res: u32, addr: u64, len: u32) -> Result<(), String> {
        self.gpu.attach_backing(res, addr, len).map_err(err)
    }
    fn upload(&mut self, res: u32, x: u32, y: u32, w: u32, h: u32, offset: u64, stride: u32) -> Result<(), String> {
        self.gpu.transfer_to_host_3d(self.ctx, res, x, y, w, h, offset, stride).map_err(err)?;
        self.backing_upload_pending = true;
        Ok(())
    }
    fn submit(&mut self, cmds: &[u32]) -> Result<(), String> {
        // Retire completed submissions before pushing this one. Otherwise
        // every third frame waits for itself even on an already idle GPU.
        if self.frames_since_sync != 0 && !self.backing_upload_pending
            && self.gpu.poll_complete().map_err(err)?
        {
            self.frames_since_sync = 0;
        }
        self.gpu.submit_3d(self.ctx, cmds).map_err(err)
    }
    fn set_scanout(&mut self, res: u32, w: u32, h: u32) -> Result<(), String> {
        self.gpu.set_scanout(0, res, w, h).map_err(err)
    }
    fn present(&mut self, res: u32, w: u32, h: u32) -> Result<(), String> {
        #[cfg(feature = "virgl-readback-smoke")]
        {
            self.probe.scene = res;
        }
        self.gpu.flush(res, w, h).map_err(err)
    }
    fn finish(&mut self) -> Result<(), String> {
        // GPU-команды идут последовательно в одной virtqueue, поэтому кадрам
        // не нужно ждать CPU round-trip каждый раз. Upload читает память гостя
        // напрямую — после него обязательно ждём до следующей мутации backing.
        // Для обычных кадров ограничиваем очередь тремя кадрами.
        self.frames_since_sync = self.frames_since_sync.saturating_add(1);
        if self.backing_upload_pending || self.frames_since_sync >= 3 {
            if self.backing_upload_pending {
                self.upload_drains = self.upload_drains.saturating_add(1);
            } else {
                self.throttle_drains = self.throttle_drains.saturating_add(1);
            }
            self.gpu.wait().map_err(err)?;
            self.frames_since_sync = 0;
            self.backing_upload_pending = false;
        } else {
            self.gpu.kick();
        }
        Ok(())
    }
}

/// Пытается поднять virgl: устройство, контекст, разрешение экрана.
fn init_virgl(pci: &PciInventory, software: &mut Option<VirtioGpu>) -> Option<(VirglDevice, u32, u32)> {
    let Some(dev) = pci
        .devices()
        .iter()
        .find(|d| d.virtio_device_type == Some(VirtioDeviceType::Gpu))
    else {
        println!("Orbita OS: no supported virtio-gpu PCI candidate; using GOP");
        return None;
    };
    let mut gpu = match VirtioGpu::init(dev) {
        Ok(g) => g,
        Err(e) => {
            println!("Orbita OS: virtio-gpu init failed: {e:?}");
            return None;
        }
    };
    // Polling by spin count alone can cost minutes of TCG time if the
    // host drops a fence. Stop using this GPU on a control queue timeout.
    let hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    gpu.set_control_timeout(rdtsc, (hz * 3.0) as u64);
    println!("Orbita OS: {}", gpu.describe());
    if cfg!(feature = "phone") {
        // The virtual phone panel owns one fixed portrait scanout, independent
        // of the size advertised by the host window or the firmware.
        *software = Some(gpu);
        return None;
    }
    let mut compositor = vulkan::Compositor::default();
    let mut venus = None;
    let mut inspected = 0;
    if gpu.virgl {
        for i in 0..gpu.num_capsets.min(MAX_CAPSET_INFO_REQUESTS) {
            match gpu.capset_info(i) {
                Ok((id, version, size)) => {
                    inspected += 1;
                    if is_venus_capset(id) && version == 0 {
                        venus = Some(size);
                    }
                    println!("Orbita OS: virtio-gpu capset index={i} id={id} version={version} bytes={size}");
                }
                Err(GpuError::Device(status)) => {
                    println!("Orbita OS: virtio-gpu capset index={i} rejected ({status:#x})");
                }
                Err(e) => {
                    println!("Orbita OS: virtio-gpu capset query stopped: {e:?}");
                    // A transport timeout can leave outstanding queue ownership.
                    // Do not submit a subsequent context command through it.
                    gpu.shutdown();
                    return None;
                }
            }
        }
    }
    println!(
        "Orbita OS: virtio-gpu capabilities capsets={inspected}/{} offered={:#x} venus={:?}",
        gpu.num_capsets,
        gpu.offered_features,
        venus_prerequisites(gpu.offered_features, venus.is_some())
    );
    if let Some(size) = venus {
        // SAFETY: this is the sole owner during initialization, before
        // creation of the display context or any user-mode GPU client.
        const COMPOSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/compose.spv"));
        let display = orbita_hw::virtio_gpu::venus::DisplayProgram {
            shader: include_bytes!(concat!(env!("OUT_DIR"), "/desktop.spv")),
            sizes: orbita_virgl::renderer::compute::SIZES,
        };
        match unsafe {
            gpu.query_venus(
                size,
                COMPOSE,
                Some(display),
                crate::paging_setup::mapped_device_pages,
            )
        } {
            Ok(report) => {
                let v = report.loader;
                println!(
                    "Orbita OS: Venus vkEnumerateInstanceVersion {}.{}.{} reply=shm",
                    v >> 22,
                    (v >> 12) & 1023,
                    v & 4095
                );
                let v = report.api;
                println!(
                    "Orbita OS: Venus vkCreateDevice OK api={}.{}.{} vendor={:#x} device={:#x} type={} queue={} name={}",
                    v >> 22,
                    (v >> 12) & 1023,
                    v & 4095,
                    report.vendor,
                    report.device,
                    report.kind,
                    report.family,
                    report.name
                );
                println!("Orbita OS: Venus vkCmdDispatch compose RGBA8 65536/65536 readback=exact");
                println!(
                    "Orbita OS: Venus display pipeline ready={}",
                    gpu.has_venus_display()
                );
                compositor.adapter = Some(format!(
                    "{} · {}",
                    if report.kind == 4 { "CPU" } else { "GPU" },
                    report.name
                ));
            }
            Err(error) => {
                println!("Orbita OS: Venus query unavailable: {error:?}");
                if error.lost_queue() {
                    gpu.shutdown();
                    return None;
                }
            }
        }
    }
    if !gpu.virgl {
        if cfg!(feature = "wallpaper-timing") {
            println!("Orbita OS: GOP capture requested");
            gpu.shutdown();
        } else {
            *software = Some(gpu);
        }
        return None;
    }
    let (w, h) = gpu
        .display_info()
        .ok()
        .and_then(|v| v.first().copied())
        .unwrap_or((1280, 800));
    println!("Orbita OS: virgl display {}x{}", w, h);
    if let Err(e) = gpu.ctx_create(1, "orbita-ui") {
        println!("Orbita OS: virgl ctx_create failed: {e:?}");
        gpu.shutdown();
        return None;
    }
    println!("Orbita OS: virgl context ready");
    Some((
        VirglDevice {
            compositor,
            gpu,
            ctx: 1,
            frames_since_sync: 0,
            backing_upload_pending: false,
            upload_drains: 0,
            throttle_drains: 0,
            pointer_frames: 0,
            #[cfg(feature = "virgl-readback-smoke")]
            probe: ReadbackProbe::default(),
        },
        w,
        h,
    ))
}


// ------------------------------------------------------------------ сеть

/// Один круг обслуживания сети (то же, что делал текстовый цикл).
fn service_network(
    k: &KernelRefs,
    dhcp_started: &mut bool,
    dhcp_logged: &mut bool,
    dhcp6_started: &mut bool,
    dhcp6_logged: &mut bool,
) -> bool {
    let (net, nic) = unsafe { (&mut *k.net, &mut *k.nic) };
    let Some(nic) = nic.as_mut() else {
        net.tcp_tick((now_s() * 1000.0) as u64);
        crate::tcp_echo_service(net);
        return net.service_downloads();
    };
    let now = (now_s() * 1000.0) as u64;
    crate::net_irq::poll_link(nic, net, now);
    net.tcp_tick(now);
    *dhcp_logged &= net.dhcp_bound;
    *dhcp6_logged &= net.dhcp6_bound;
    if !*dhcp_started {
        *dhcp_started = net.dhcp.is_some() || net.dhcp_start();
    }
    if !*dhcp6_started {
        *dhcp6_started = net.dhcp6.is_some() || net.dhcp6_start();
    }
    nic.drain_rx_with(|frame| {
        let _ = net.receive(frame);
    });
    if net.dhcp_bound && !*dhcp_logged {
        *dhcp_logged = true;
        let iface = net.interfaces.iter()
            .find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)
            .map(|i| i.summary()).unwrap_or_default();
        println!("Orbita OS: dhcp bound ok (gui) {iface}");
    }
    if net.dhcp6_bound && !*dhcp6_logged {
        *dhcp6_logged = true;
        println!("Orbita OS: dhcp6 bound ok (gui)");
    }
    crate::tcp_echo_service(net);
    let completed = net.service_downloads();
    net.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
    completed
}

/// Report source selection without consuming an extra USB report at startup.
fn report_pointer(direct: bool, tablets: usize, panels: u8, mice: usize, ble: bool) {
    let (source, count) = if direct {
        ("Orbita VM", 1)
    } else if tablets > 0 {
        ("virtio-tablet", tablets)
    } else if mice > 0 {
        ("USB HID mouse", mice)
    } else if ble {
        ("Bluetooth LE mouse (virtual)", 1)
    } else {
        ("keyboard fallback (Ctrl+Alt)", 0)
    };
    println!("Orbita OS: pointer = {source} count={count} panel_mask={panels:#x} usb_mice={mice}");
}

// ------------------------------------------------------------------ цикл

/// Запускает графический рабочий стол. Не возвращается.
pub(crate) fn run(
    k: KernelRefs,
    debug_usb: Option<orbita_hw::xhci_debug::SerialPort>,
    output: Option<orbita_hw::audio::ac97::Ac97>,
    serial: Option<orbita_hw::virtio_serial::Serial>,
    battery: Option<orbita_mobile::Battery>,
    pci: &PciInventory,
    firmware_outputs: &crate::boot::FirmwareOutputs,
    framebuffer: &mut Framebuffer,
    quantum_hz: u64,
    cpus: u32,
    session_layout: SessionLayouts,
    memory: String,
) -> ! {
    println!("Orbita OS: gui starting (orbita-ui design system)");
    crate::abi::foreign::android::install();
    let _ = quantum_hz;
    let tsc_hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    println!("Orbita OS: tsc {} MHz", (tsc_hz / 1.0e6) as u64);
    let now = || rdtsc() as f64 / tsc_hz;

    // Fallback for GOP-only machines. Preserve a portrait panel and its pitch.
    // The tablet still reports normalized coordinates of the full display.
    let full = (framebuffer.width(), framebuffer.height());
    let origin = if cfg!(feature = "phone") {
        framebuffer.clear();
        let (w, h) = if full.0 < full.1 {
            full
        } else {
            (full.0.min(600), full.1.min(1024))
        };
        let origin = ((full.0-w)/2,(full.1-h)/2);
        let info = &mut framebuffer.info;
        let offset = (origin.1*info.stride + origin.0) * info.bytes_per_pixel;
        info.base = info.base.wrapping_add(offset);
        info.size_bytes -= offset;
        info.width = w;
        info.height = h;
        origin
    } else { (0,0) };
    let mut software_device = None;
    let direct = crate::vm::active();
    let virgl = if direct {
        println!("Orbita OS: native VM Vulkan scanout {}", crate::vm::adapter());
        None
    } else { init_virgl(pci, &mut software_device) };
    let virgl_size = virgl.as_ref().map(|(_, w, h)| (*w, *h));
    let active_renderer = Rc::new(Cell::new(Renderer::Firmware));
    let vulkan_adapter = virgl.as_ref().and_then(|(dev, _, _)| dev.compositor.adapter.clone());
    let info = SysInfo {
        os: String::from("Orbita OS 0.1.0"),
        machine: String::from(if direct { "x86_64 Orbita VM" } else { "x86_64 UEFI" }),
        cpus,
        memory,
        gpu: String::from(if direct {crate::vm::adapter()} else {"UEFI GOP"}),
        renderer: String::from(if direct {"CPU · Vulkan scanout"} else {"программный (CPU)"}),
        hostname: String::from("orbita"),
    };
    #[cfg(feature = "test-win-input")]
    let win_input = Rc::new(win_input::Probe::default());
    #[cfg(feature = "test-source-input")]
    let input_probe = Rc::new(crate::hosts::InputProbe::default());
    let port = KernelPort {
        #[cfg(feature = "test-android-bootstrap")]
        apk_probe: Default::default(),
        #[cfg(feature = "test-source-input")]
        input_probe: input_probe.clone(),
        #[cfg(feature = "test-win-input")]
        win_input: win_input.clone(),
        #[cfg(feature = "test-source-return")]
        terminal: Default::default(),
        k, vpn_name: None, debug_usb, next_report: 0, devices: devices::PlatformDevices::new(serial, battery),
        runtime: ShellRuntime::new(), info, active_renderer: active_renderer.clone(), vulkan_adapter,
    };
    unsafe {
        seed_home(&mut *k.fs);
        #[cfg(feature="test-kit")]
        match orbita_ui::shell::resources::samples::install(&mut *k.fs) {
            Ok(n)=>println!("Orbita OS: test-kit ready, new files={n}"),
            Err(err)=>println!("Orbita OS: test-kit unavailable {err:?}"),
        }
        if let Err(e) = orbita_ui::shell::resources::install(&mut *k.fs) {
            println!("Orbita OS: UI resources unavailable {e:?}");
        }
        let env = &mut *k.env;
        if env.cwd() == "/" {
            env.set_cwd("/home/user");
        }
    }
    #[cfg(feature = "test-kit")]
    let lab_mouse = port.devices.lab_mouse();
    let mut desktop = Desktop::new(Box::new(port));
    let mut shell_design = orbita_shell::design::Design::new("shell").unwrap();
    desktop.session_keyboard_layout = session_layout;
    if cfg!(feature = "phone") { desktop.enable_phone(); }
    #[cfg(all(feature = "keyboard-installed-persist", not(feature = "live-usb")))]
    {
        desktop.installed_layout_persistence = true;
    }
    let mut persisted_appearance = crate::appearance::current().appearance;
    desktop.settings.set_appearance(persisted_appearance);

    use orbita_ui::shell::wallpaper::preference as wallpaper_preference;
    use orbita_ui::shell::profile;
    let mut persisted_profile = profile::encode(&desktop.settings);
    let mut persisted_wallpaper = None;
    if !cfg!(feature = "live-usb") {
        // Like keyboard restore below, before any other disk use by the desktop.
        if let Some((diskfs, disk, _)) = unsafe { (*k.disk).as_mut() } {
            if let Some(raw) = diskfs.read_file_limited(disk, crate::disk::PROFILE_PATH, profile::SIZE) {
                if profile::restore(&mut desktop.settings, &raw) {
                    persisted_profile = profile::encode(&desktop.settings);
                    println!("Orbita OS: desktop profile restored");
                }
            }
            if let Some(wallpaper) = diskfs
                .read_file_limited(disk, crate::disk::WALLPAPER_PATH, wallpaper_preference::RECORD_BYTES)
                .and_then(|bytes| wallpaper_preference::decode(&bytes))
            {
                // Keep this a request: the renderer still verifies the bundled image.
                desktop.restore_wallpaper(wallpaper);
            }
        }
    }


    // SAFETY: no other user of KernelRefs holds a reference to the disk
    // during desktop setup. Live boots have no persistent storage.
    desktop.restore_background();
    let restored_layout = if cfg!(feature = "live-usb") {
        None
    } else {
        unsafe { (*k.disk).as_mut() }.and_then(|(diskfs, disk, _)| {
            diskfs.read_file_limited(disk, KEYBOARD_LAYOUT_PATH, LayoutPreference::SIZE)
                .and_then(|bytes| LayoutPreference::decode(&bytes))
        })
    };
    let mut persisted_layout = restored_layout.unwrap_or_default();
    #[cfg(feature = "live-usb")]
    // SAFETY: desktop setup on the BSP precedes launching any user processes.
    let mut usb_session = crate::live::session::Session::mount(unsafe { &mut *k.fs }, &mut desktop);
    #[cfg(feature = "live-usb")]
    if usb_session.is_some() {
        persisted_layout = LayoutPreference {
            layout: desktop.settings.keyboard_layout,
            shortcut: desktop.settings.layout_shortcut,
        };
    }
    let mut reported_layout = persisted_layout.layout;
    let mut reported_session = None;
    desktop.settings.keyboard_layout = persisted_layout.layout;
    desktop.settings.layout_shortcut = persisted_layout.shortcut;
    println!("Orbita OS: keyboard layout startup={} source={}", persisted_layout.layout.label(),
             if restored_layout.is_some() { "disk" } else { "default" });

    let mut tablets:Vec<_> = pci.devices().iter()
        .filter(|d|d.virtio_device_type == Some(VirtioDeviceType::Input))
        .filter_map(|d|VirtioTablet::init(d).ok())
        .take(orbita_video::outputs::MAX_HEADS)
        .collect();
    let mut active_tablet=0;
    let mut usb_cursor: Option<Vec2> = None;
    let panels=tablets.iter().filter_map(VirtioTablet::panel).fold(0u8,|bits,head|bits | (1<<head));
    let mut reported_mice = None;

    let mut gpu = match virgl {
        Some((mut dev, w, h)) => match GpuRenderer::new(&mut dev, w, h, &desktop.ui.p.fonts.atlas) {
            Ok(mut r) => {
                r.clock = Some(now_s);
                if dev.gpu.has_venus_display() {
                    println!("Orbita OS: Vulkan/Venus compositor initialized {}x{}", w, h);
                } else {
                    println!("Orbita OS: gui renderer = virgl GPU {}x{}", w, h);
                }
                Some((dev, r))
            }
            Err(e) => {
                println!("Orbita OS: virgl renderer init failed: {e} — программный режим");
                dev.gpu.shutdown();
                None
            }
        },
        None => None,
    };
    let mut outputs = software_device.and_then(|dev| monitors::Monitors::start(dev, &mut desktop, panels));
    if outputs.is_none() && !direct && gpu.is_none() && !cfg!(feature = "phone") {
        outputs=monitors::Monitors::start_firmware(firmware_outputs,&mut desktop);
    }
    let (mut width, mut height) = if gpu.is_some() { virgl_size } else {
        outputs.as_ref().map(monitors::Monitors::dimensions)
    }.unwrap_or_else(|| (framebuffer.width() as u32, framebuffer.height() as u32));
    if let Some(host) = &outputs {
        if !host.is_firmware() { active_renderer.set(Renderer::Virtio2d); }
    } else if direct {
        desktop.vm_display(width,height);
    } else {
        desktop.fixed_display(width, height, gpu.is_some());
    }
    let mut native = native::start(width, height);
    if native.is_some() {
        active_renderer.set(Renderer::NativeVulkan);
    }
    let mut soft = SoftRenderer::new(width, height);
    // Resolve the initial image before the first frame. No intermediate
    // procedural background or duplicate boot-size surface is necessary.
    desktop.prepare_initial_background();
    let mut pipeline = if gpu.is_none() && !direct {
        raster::Pipeline::start(&mut soft, width as usize, height as usize, &desktop)
    } else {
        None
    };
    let mut back = if gpu.is_none() && pipeline.is_none() {
        vec![0u32; (width * height) as usize]
    } else {
        Vec::new()
    };

    let mut keys = KeyDecoder::new();
    let mut keyboard_pointer = KeyboardPointer::default();
    #[cfg(feature = "screenshot-notice-open-pilot")]
    let mut viewer = screenshot_viewer::GopViewer::default();
    #[cfg(feature = "screenshot-preview")]
    let mut screenshot = screenshot_preview::GopSelection::default();
    #[cfg(feature = "screenshot-preview")]
    let mut queued_viewer: Option<u64> = None;
    #[cfg(feature = "screenshot-notice-pilot")]
    let mut screenshot_notice_pending = None;
    let mut fps = 0.0f32;
    let mut frames_in_window = 0u32;
    let mut window_start = now();
    let mut cpu_ms = 0.0f32;
    let mut gpu_ms = 0.0f32;
    let mut last_sync = now();
    let mut next_writeback = last_sync + 0.50;
    let mut changed = 0usize;
    let mut deferred = 0usize;
    let mut notified_deferred = false;
    let mut dhcp_started = false;
    let mut dhcp_logged = false;
    let mut dhcp6_started = false;
    let mut dhcp6_logged = false;
    let mut logged_first = false;
    let mut vm_line = Vec::new();
    let mut vm_pointer = None;
    let mut last_display_check = now();
    let mut pacer = orbita_ui::anim::FramePacer::default();
    let mut standby = raster::IdleWallpaper::default();
    let mut drag_batch = orbita_ui::gfx::timing::DragBatch::default();
    let mut timings = FrameTimings::default();
    let mut pointer = None;
    #[cfg(feature = "desktop-input-turn")]
    let mut button_turn = button_turn::Turn::default();
    let mut frame_input = None;
    let mut animating = true;
    let mut rendered = false;
    let mut playback = playback::Output::new(output, &mut desktop);
    let mut link_clock = devices::LinkClock::default();
    #[cfg(feature = "desktop-job-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/orbit-note.orbpkg");
        println!("Orbita OS: view smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-calculator-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/calculator.orbpkg");
        println!("Orbita OS: native calculator smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-about-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/about.orbpkg");
        println!("Orbita OS: native about smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-monitor-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/monitor.orbpkg");
        println!("Orbita OS: native monitor smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-files-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/files.orbpkg");
        println!("Orbita OS: native files smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-settings-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/settings.orbpkg");
        println!("Orbita OS: native settings smoke {:?}", result.lines);
    }
    #[cfg(feature = "desktop-images-smoke")]
    {
        let result = desktop.sys.exec("bg /apps/images.orbpkg");
        println!("Orbita OS: native images smoke {:?}", result.lines);
    }

    // A finished AP frame must not wait for another network poll, native
    // quantum or UI recording. Each checkpoint consumes at most one ready
    // frame and never waits for the workers to complete.
    macro_rules! present_ready {
        () => {
            #[cfg(feature = "test-win-raster")]
            let mut win_cost = None;
            if let Some((updated, elapsed, stamp)) = pipeline.as_mut().and_then(|p| p.present(
                framebuffer, outputs.as_mut().filter(|h| !h.direct_gop()),
                #[cfg(feature = "test-win-raster")]
                &mut win_cost,
            )) {
                if updated {
                    let submitted = now();
                    timings.presented(stamp, submitted);
                    #[cfg(feature = "test-kit")]
                    between::presented(stamp, submitted);
                    #[cfg(feature = "test-win-input")]
                    if let Some(record) = win_input.presented(stamp.started(), submitted, |id| win_visible(&desktop, id)) {
                        orbita_platform::log_line_fmt(format_args!("{record}"));
                        #[cfg(feature = "test-win-raster")]
                        if let Some(cost) = win_cost.and_then(|cost| record.raster(cost)) {
                            orbita_platform::log_line_fmt(format_args!("{cost}"));
                        }
                    }
                    #[cfg(feature = "test-source-input")]
                    if let Some(record) = input_probe.presented(stamp.started(), submitted) {
                        orbita_platform::terminal_record_fmt(format_args!("{record}"));
                    }
                }
                if !logged_first {
                    println!("Orbita OS: gui first frame (software) async AP");
                    if cfg!(feature = "phone") { println!("Orbita OS: phone shell ready"); }
                    logged_first = true;
                }
                gpu_ms = elapsed;
                rendered |= updated;
            }
        };
    }

    let mut retire_gpu = false;
    loop {
        // Submit the previous frame before polling its queued diagnostics.
        #[cfg(feature = "test-source-return")]
        orbita_platform::drain_terminal_records();
        #[cfg(feature = "test-kit")]
        charge(Part::Draw);
        if gpu.as_ref().is_some_and(|(dev, _)| retire_gpu || dev.gpu.timed_out()) {
            // A timed out control ring must never receive another submission.
            // Keep the original atlas for any outstanding host read if reset
            // was not acknowledged. Software rendering then owns a fresh copy.
            let (dev, renderer) = gpu.take().unwrap();
            let reset = dev.gpu.shutdown();
            if !reset {
                core::mem::forget((dev.compositor, renderer));
                let atlas = &mut desktop.ui.p.fonts.atlas.pixels;
                let replacement = atlas.clone();
                core::mem::forget(core::mem::replace(atlas, replacement));
            } else {
                drop((dev.compositor, renderer));
            }
            active_renderer.set(Renderer::Firmware);
            (width, height) = (framebuffer.width() as u32, framebuffer.height() as u32);
            desktop.fixed_display(width, height, false);
            soft = SoftRenderer::new(width, height);
            pipeline = raster::Pipeline::start(&mut soft, width as usize, height as usize, &desktop);
            let pixels = if pipeline.is_none() { width as usize * height as usize } else { 0 };
            orbita_video::outputs::reset_canvas(&mut back, pixels);
            logged_first = false;
            pointer = None;
            println!("Orbita OS: gpu retired reset={reset} fallback=GOP {width}x{height}");
        }
        if logged_first {
            let stamp = now();
            playback.poll(&mut desktop, (stamp * 1000.) as u64);
            link_clock.service(&mut desktop, stamp);
        }
        present_ready!();
        // Freeze the GOP layout until a selection or viewer releases its
        // backing pixels. Do not read a band while it belongs to an AP.
        #[cfg(feature = "screenshot-preview")]
        if (screenshot.submitted() || queued_viewer.is_some())
            && let Some(pipe) = &mut pipeline
        {
            if !pipe.ready() {
                pipe.flush_pending(&mut desktop.ui.p);
                core::hint::spin_loop();
                continue;
            }
            let request = queued_viewer.take();
            if !desktop.sign_in_active() && let Some(scene) = pipe.capture(width, height) {
                back = scene;
                if screenshot.submitted() {
                    screenshot.arm();
                } else {
                    #[cfg(feature = "screenshot-notice-open-pilot")]
                    if let Some(preview) = request.and_then(|id| desktop.screenshot_preview_for_notice(id))
                        && viewer.show(preview, framebuffer, &mut back, width, height)
                    {
                        continue;
                    }
                    #[cfg(not(feature = "screenshot-notice-open-pilot"))]
                    let _ = request;
                    back = Vec::new();
                }
            } else {
                screenshot = screenshot_preview::GopSelection::default();
                back = Vec::new();
                pacer.invalidate();
                println!("Orbita OS: screenshot scene unavailable");
            }
        }
        let modal = false;
        #[cfg(feature = "screenshot-preview")]
        let modal = modal || screenshot.busy();
        #[cfg(feature = "screenshot-notice-open-pilot")]
        let modal = modal || viewer.active();
        if let Some(host) = &mut outputs {
            host.flush(now());
            if !modal && pipeline.as_ref().is_none_or(raster::Pipeline::ready) {
                let configured = !host.lost() && host.poll(&mut desktop, now());
                if configured || host.lost() {
                    (width, height) = if host.lost() {
                        outputs.take().unwrap().stop();
                        active_renderer.set(Renderer::Firmware);
                        let (w, h) = (framebuffer.width() as u32, framebuffer.height() as u32);
                        desktop.fixed_display(w, h, false);
                        (w, h)
                    } else {
                        host.dimensions()
                    };
                    // A change of primary, mirroring or rotation also needs
                    // a fresh frame when the outer dimensions are unchanged.
                    drop(pipeline.take());
                    soft = SoftRenderer::new(width, height);
                    pipeline = raster::Pipeline::start(&mut soft, width as usize, height as usize, &desktop);
                    let pixels = if pipeline.is_none() { width as usize * height as usize } else { 0 };
                    orbita_video::outputs::reset_canvas(&mut back, pixels);
                    pointer = None;
                    rendered = false;
                }
            }
        }
        #[cfg(feature = "test-kit")]
        charge(Part::Service);
        let download_ready = service_network(
            &k,
            &mut dhcp_started,
            &mut dhcp_logged,
            &mut dhcp6_started,
            &mut dhcp6_logged,
        );

        #[cfg(feature = "test-kit")]
        charge(Part::Network);
        // AP rendering uses its own immutable scene. Only the event loop
        // touches the RAM namespace and the mounted disk between input polls.
        if !cfg!(feature = "live-usb") && now() >= next_writeback {
            next_writeback = now() + 0.50;
            // SAFETY: no shell, UI, or package store holds either borrow here.
            if let Some((fs, disk, _)) = unsafe { (*k.disk).as_mut() } {
                let report = fs.poll_desktop_mirror(disk, unsafe { &mut *k.fs }, 8);
                changed += report.saved + report.removed;
                deferred += report.failed;
                if report.pending {
                    next_writeback = 0.0;
                } else {
                    if changed != 0 {
                        println!("Orbita OS: vfs sync wrote {changed} file(s) to disk");
                    }
                    if deferred != 0 {
                        next_writeback = now() + 5.0;
                        println!("Orbita OS: vfs sync deferred {deferred} entries");
                        if !notified_deferred {
                            use orbita_ui::shell::{Notice, Status};
                            let lang = desktop.settings.language;
                            desktop.notify(Notice::new(
                                lang.text("Не все изменения сохранены", "Some changes could not be saved"),
                                lang.text("Проверьте место на диске и длину имён. Повторю запись.", "Check free space and file names. Retrying."),
                                Status::Danger,
                            ));
                        }
                    }
                    notified_deferred = deferred != 0;
                    changed = 0;
                    deferred = 0;
                }
            }
        }

        // Окно QEMU сменило размер — подстраиваем разрешение (любой экран).
        #[cfg(feature = "test-kit")]
        charge(Part::Disk);
        if now() - last_display_check > 0.25 {
            last_display_check = now();
            if let Some((dev, r)) = gpu.as_mut() {
                if dev.gpu.display_changed() {
                    if let Some((w, h)) = dev.gpu.display_info().ok().and_then(|v| v.first().copied()) {
                        match r.resize(dev, w, h) {
                            Ok(()) => {
                                println!("Orbita OS: display resized to {}x{}", w, h);
                                width = w;
                                height = h;
                                desktop.fixed_display(w, h, true);
                            }
                            Err(e) => {
                                println!("Orbita OS: resize failed: {e}");
                                retire_gpu = true;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        if gpu.as_ref().is_some_and(|(dev, _)| dev.gpu.timed_out()) {
            continue;
        }
        // The host reports ordered transitions. Consume at most one pointer
        // transition per frame, rather than collapsing a tap into its release.
        let vm_event = if crate::vm::active() {
            if logged_first {
                let locked = desktop.sign_in_active();
                vm_console(&k, desktop.sys.as_mut(), &mut vm_line, locked);
            }
            orbita_proto::vm::Sample::decode(crate::vm::input(orbita_proto::vm::EVENT))
        } else { None };
        if let Some(orbita_proto::vm::Sample::Resize(mode)) = vm_event
            && !cfg!(feature = "phone") && gpu.is_none() && outputs.is_none() && pipeline.is_none()
            && crate::vm::resize(mode, &mut framebuffer.info, &mut back)
        {
            (width,height)=(framebuffer.width() as u32,framebuffer.height() as u32);
            // A new renderer starts with an empty damage history. No old
            // frame or clipped cursor is reused with the new row pitch.
            if native.as_mut().is_some_and(|canvas| !canvas.resize(width, height)) {
                native = None;
                active_renderer.set(Renderer::Firmware);
                println!("Orbita OS: native VM canvas resize failed, using CPU");
            }
            soft=SoftRenderer::new(width,height);
            desktop.vm_display(width,height);
            pointer=None;
            vm_pointer=None;
            rendered=false;
            pacer.invalidate();
            println!("Orbita OS: native VM display resized to {width}x{height}");
        }
        // Do not infer HiDPI from a wide multi-head canvas. Each
        // software scanout applies its own saved scale after composition.
        let scale = if outputs.as_ref().is_some_and(|h| !h.direct_gop()) { 1.0 } else { ui_scale(width, height) };
        #[cfg(feature = "test-kit")]
        charge(Part::Display);
        let mut input = FrameInput { width, height, scale, time: now(), ..Default::default() };
        let layout_shortcut = desktop.settings.layout_shortcut;
        #[cfg(feature = "screenshot-notice-open-pilot")]
        let layout_shortcut = if viewer.active() { LayoutShortcut::Disabled } else { layout_shortcut };
        let mut keyboard_input = pacer.poll_keyboard(input.time, || {
            let Some(sc) = poll_ps2_data() else { return false };
            keys.feed(sc, &mut input.keys, &mut input.text, &mut desktop.settings.keyboard_layout, &mut desktop.session_keyboard_layout, layout_shortcut);
            true
        });
        let usb = {
            let usb = crate::usb::poll(input.time);
            let usb_mice = usb.mice;
            #[cfg(feature = "test-kit")]
            let (usb, ble) = lab_mouse.combine(usb);
            #[cfg(not(feature = "test-kit"))]
            let ble = false;
            if reported_mice != Some((usb.mice, ble)) {
                // Keep the final drag position across both directions of a
                // handoff. A second mouse shares the existing USB cursor.
                if !direct && tablets.is_empty()
                    && reported_mice.is_some_and(|(n, _)| (n == 0) != (usb.mice == 0))
                {
                    keyboard_pointer.exchange_position(&mut usb_cursor);
                }
                report_pointer(direct, tablets.len(), panels, usb_mice, ble);
                reported_mice = Some((usb.mice, ble));
            }
            usb
        };
        for &action in usb.volume.iter().flatten() {
            use orbita_hw::usb_hid::mouse::VolumeKey;
            keyboard_input = true;
            match action {
                VolumeKey::Mute => desktop.hardware_mute(),
                VolumeKey::Louder => desktop.hardware_volume(true),
                VolumeKey::Quieter => desktop.hardware_volume(false),
            }
        }
        keyboard_input |= !usb.keys.is_empty();
        for &sc in &usb.keys {
            keys.feed(sc, &mut input.keys, &mut input.text, &mut desktop.settings.keyboard_layout, &mut desktop.session_keyboard_layout, layout_shortcut);
        }
        match vm_event {
            Some(orbita_proto::vm::Sample::Key { scan, extended, down }) => {
                let mut feed = |code| keys.feed(code, &mut input.keys, &mut input.text,
                    &mut desktop.settings.keyboard_layout, &mut desktop.session_keyboard_layout, layout_shortcut);
                if extended { feed(0xe0); }
                feed(scan | if down { 0 } else { 0x80 });
                keyboard_input = true;
            }
            Some(orbita_proto::vm::Sample::Pointer { x, y, buttons, wheel }) => {
                vm_pointer = Some((Vec2::new(
                    (x as f32).min(width.saturating_sub(1) as f32) / scale,
                    (y as f32).min(height.saturating_sub(1) as f32) / scale,
                ), MouseButtons(buttons)));
                input.wheel.y = -(wheel as f32) * 48.;
            }
            _ => {}
        }
        #[cfg(feature = "test-source-input")]
        let enter_poll = {
            use orbita_ui::input::Key;
            let presses = input.keys.iter().filter(|e| e.down && e.key == Key::Enter).count();
            (presses == 1).then(|| (input.time, now()))
        };
        #[cfg(feature = "test-kit")]
        charge(Part::Keyboard);
        input.mods = keys.mods.logical();
        if let Some((position, buttons)) = vm_pointer {
            input.mouse = Some(position);
            input.buttons = buttons;
        } else if !tablets.is_empty() {
            // Consume at most one complete report across all queues in
            // a frame. An idle device cannot undo a click on another head.
            let mut state=None;
            for (i,tablet) in tablets.iter_mut().enumerate() {
                let report=tablet.poll();
                if report.moved {
                    active_tablet=i;
                    // A fresh absolute report takes ownership back from
                    // a relative USB mouse, including on a second head.
                    usb_cursor = None;
                    state=Some(report);
                    break;
                }
                if i==active_tablet {state=Some(report);}
            }
            let s=state.unwrap();
            input.mouse = if cfg!(feature = "phone") && outputs.is_none() {
                Some(Vec2::new((s.x * full.0 as f32 - origin.0 as f32)/scale,
                          (s.y * full.1 as f32 - origin.1 as f32)/scale))
            } else if let Some(host) = outputs.as_ref().filter(|h| !h.direct_gop())
                && let Some(id) = host.tablet_output(tablets[active_tablet].panel())
            {
                host.project(id,s.x,s.y).map(|p|p.scale(1./scale))
            } else {
                Some(Vec2::new(s.x * width as f32 / scale, s.y * height as f32 / scale))
            };
            if input.mouse.is_some() {
                input.buttons = MouseButtons(s.buttons);
                input.wheel = Vec2::new(0.0, -(s.wheel as f32) * 48.0);
            }
        } else if usb.mice == 0 {
            keyboard_pointer.apply(&mut input);
        }
        if usb.mice > 0 {
            let w = width as f32 / scale;
            let h = height as f32 / scale;
            if let Some(pen) = usb.pen {
                let (x, y) = pen.pixels(width, height);
                usb_cursor = Some(Vec2::new((x as f32 / scale).min((w - 1.).max(0.)),
                                            (y as f32 / scale).min((h - 1.).max(0.))));
            } else if tablets.is_empty() || usb.dx != 0 || usb.dy != 0 || usb.buttons != 0 || usb.wheel != 0 {
                let p = usb_cursor.get_or_insert_with(|| input.mouse.unwrap_or(Vec2::new(w * 0.5, h * 0.5)));
                p.x = (p.x + usb.dx as f32 / scale).clamp(0., (w - 1.).max(0.));
                p.y = (p.y + usb.dy as f32 / scale).clamp(0., (h - 1.).max(0.));
            }
            if let Some(p) = usb_cursor { input.mouse = Some(p); }
            if !input.buttons.has(MouseButtons::LEFT) {
                input.pen_pressure = usb.pen_pressure;
            }
            input.buttons.0 |= usb.buttons;
            input.wheel.y -= usb.wheel as f32 * 48.;
        } else {
            usb_cursor = None;
        }
        // This overlay draws directly into one GOP. Do not change the
        // selected renderer or retire additional displays to enable it.
        #[cfg(feature = "screenshot-preview")]
        let can_capture = !direct && gpu.is_none() && native.is_none()
            && outputs.as_ref().is_none_or(monitors::Monitors::direct_gop);
        #[cfg(all(feature = "screenshot-notice-save-pilot", not(feature = "live-usb")))]
        desktop.enable_screenshot_notice_save(can_capture);
        #[cfg(feature = "screenshot-notice-open-pilot")]
        desktop.enable_screenshot_notice_open(can_capture);
        #[cfg(feature = "screenshot-notice-open-pilot")]
        if !desktop.sign_in_active() && viewer.route(&input, framebuffer, &mut back) {
            if !viewer.active() && pipeline.is_some() {
                back = Vec::new();
                pacer.invalidate();
            }
            continue;
        }
        #[cfg(feature = "screenshot-preview")]
        if !desktop.sign_in_active() && can_capture && logged_first && screenshot.route(
            &mut input, framebuffer, &mut back,
            |clean_input, fb, scene| {
                desktop.frame_without_cursor(clean_input);
                if let Some(pipe) = &mut pipeline {
                    pipe.submit(&mut desktop, FrameStamp::new(clean_input.time, None));
                    return false;
                }
                let frame = desktop.ui.p.frame();
                let damage = soft.render(frame, &desktop.ui.p.fonts.atlas, scene, clean_input.width as usize);
                present_gop(fb, scene, clean_input.width, &damage);
                true
            },
        ) {
            if !screenshot.busy() && pipeline.is_some() {
                back = Vec::new();
                pacer.invalidate();
            }
            #[cfg(any(
                feature = "screenshot-clipboard-pilot",
                all(feature = "screenshot-file-pilot", not(feature = "live-usb"))
            ))]
            if let Some(crop) = screenshot.take_capture() {
                #[cfg(feature = "screenshot-clipboard-pilot")]
                let copied = {
                    #[cfg(feature = "screenshot-notice-open-pilot")]
                    { desktop.ui.clipboard.set_capture_png_with_preview(&crop, (width as usize, height as usize)) }
                    #[cfg(not(feature = "screenshot-notice-open-pilot"))]
                    { desktop.ui.clipboard.set_capture_png(&crop) }
                };
                #[cfg(feature = "screenshot-clipboard-pilot")]
                match copied {
                    Ok(()) => {
                        println!("Orbita OS: screenshot pilot copied PNG to memory");
                        #[cfg(feature = "screenshot-notice-pilot")]
                        { screenshot_notice_pending = desktop.ui.clipboard.capture_key(); }
                    }
                    Err(error) => println!("Orbita OS: screenshot pilot could not copy: {error:?}"),
                }
                #[cfg(all(feature = "screenshot-file-pilot", not(feature = "live-usb")))]
                {
                    // SAFETY: KernelRefs designates the single-threaded desktop's
                    // live RAM volume. No callback borrows that volume here.
                    match orbita_ui::screenshot::export::save_region(unsafe { &mut *k.fs }, &crop) {
                        Ok(path) => println!("Orbita OS: screenshot pilot saved to RAM: {path}"),
                        Err(error) => println!("Orbita OS: screenshot pilot could not save: {error:?}"),
                    }
                }
            }
            continue;
        }
        #[cfg(feature = "test-win-input")]
        let win_release = pointer.and_then(|(mouse, buttons, w, h, pressure)| {
            (input.mouse.is_some() && mouse == input.mouse && (w, h) == (width, height)
                && buttons == MouseButtons::LEFT && input.buttons.0 == 0
                && pressure == input.pen_pressure && input.pen_pressure.is_none() && input.touches.is_empty()
                && !keyboard_input && input.keys.is_empty() && input.text.is_empty()
                && input.wheel.x == 0. && input.wheel.y == 0. && !desktop.sign_in_active())
                .then(|| (input.time, now()))
        });
        #[cfg(feature = "test-kit")]
        charge(Part::Pointer);
        // No desktop borrow survives across the native quantum.
        // The first layout establishes the physical viewport. Mounting a
        // fast native view before that would position it for 1280x800.
        #[cfg(feature = "test-kit")]
        charge(Part::Poll);
        #[cfg(feature = "desktop-input-turn")]
        let button = pointer.and_then(|(mouse, buttons, w, h, pressure)| {
            let down = input.buttons.0 == MouseButtons::LEFT;
            if input.mouse.is_none() || mouse != input.mouse || (w, h) != (width, height)
                || pressure != input.pen_pressure || input.pen_pressure.is_some()
                || !((buttons == 0 && down) || (buttons == MouseButtons::LEFT && input.buttons.0 == 0))
                || !input.touches.is_empty() || input.mods != Default::default()
                || keyboard_input || !input.keys.is_empty() || !input.text.is_empty()
                || input.wheel.x != 0. || input.wheel.y != 0. || desktop.sign_in_active()
            {
                return None;
            }
            let (owner, window) = crate::abi::button_owner(&desktop, down, None)?;
            Some(button_turn::Button { owner, window, down })
        });
        #[cfg(feature = "desktop-input-turn")]
        let posted = button_turn.before(button);
        #[cfg(not(feature = "desktop-input-turn"))]
        let posted = None;
        let completed = if let Some(result) = posted {
            result
        } else if pointer.is_some() {
            let starting_frame = pipeline.as_ref().is_some_and(|p| p.starting_frame(now()));
            unsafe { crate::abi::poll_background(&mut *k.fs, starting_frame) }
        } else { None };
        present_ready!();
        // SAFETY: the ABI released the RAM volume before returning. Native
        // window mounting does not call into the shell or SystemPort.
        let mounted = crate::abi::mount_workspace(&mut desktop);
        let (window_changed, response, canvas_active) = crate::abi::sync_windows(
            &mut desktop, completed.as_ref().and_then(|(_, id, _)| *id), unsafe { &mut *k.fs },
            frame_input.take(),
        );
        // SAFETY: no process or SystemPort call borrows the RAM volume here.
        // Only revisions and per-file generations are compared for a stable design.
        let design_changed = desktop.refresh_designs(&mut shell_design, unsafe { &*k.fs });
        // Keep block transfers moving while the renderer skips idle frames.
        #[cfg(feature = "test-kit")]
        charge(Part::Bridge);
        // SAFETY: neither the ABI nor the design loader retains a volume borrow.
        #[cfg(feature = "live-usb")]
        crate::live::session::Session::poll(&mut usb_session, unsafe { &*k.fs }, &mut desktop, now());
        #[cfg(feature = "test-kit")]
        charge(Part::Changes);
        let state = (input.mouse, input.buttons.0, width, height, input.pen_pressure);
        let installed = desktop.service_install();
        let user_input = pointer.is_some_and(|(mouse, buttons, _, _, pressure)| {
            mouse != input.mouse || buttons != input.buttons.0 || pressure != input.pen_pressure
        }) || keyboard_input || input.wheel.y != 0.0 || !input.keys.is_empty() || !input.text.is_empty();
        let dirty = download_ready || installed || raster::take_redraw() || design_changed || window_changed || mounted || completed.is_some();
        present_ready!();
        // Preserve the last recorded pointer until the next layout. A
        // release carries its own final delta and always bypasses this gate.
        let backlogged = pipeline.as_ref().is_some_and(|p| p.backlogged());
        let motion_only = backlogged && !dirty && response.is_none()
            && !keyboard_input && input.keys.is_empty() && input.text.is_empty()
            && input.wheel.x == 0. && input.wheel.y == 0.
            && input.mouse.is_some() && input.buttons.0 == MouseButtons::LEFT
            && pointer.is_some_and(|(mouse, buttons, w, h, pressure)| mouse != input.mouse
                && pressure == input.pen_pressure
                && buttons == input.buttons.0 && (w, h) == (width, height))
            && desktop.ui.theme.mode == desktop.settings.mode && desktop.dragging_window();
        if drag_batch.defer(input.time, motion_only, backlogged) {
            core::hint::spin_loop();
            continue;
        }
        let deferred = drag_batch.take();
        let pointer_changed = pointer != Some(state);
        let changed = dirty || pointer_changed || user_input || deferred.is_some();
        pointer = Some(state);
        // Client label changes must draw immediately but are not user
        // activity. Do not start another interaction tail on every tick.
        let interaction = pointer_changed || user_input || deferred.is_some();
        if dirty {
            pacer.invalidate();
        }
        let slow_idle = !changed && input.buttons.0 == 0 && !animating
            && !link_clock.dirty && desktop.quiet_wait();
        #[cfg(feature = "test-kit")]
        charge(Part::Layout);
        // Consume even stale hints. A due frame already polls all tabs, and
        // an active gesture or display transition always has priority.
        #[cfg(feature = "v8-callbacks")]
        let callback = crate::abi::script::PULSE.take();
        if !pacer.due_at_with_idle(
            now(), interaction, animating || link_clock.dirty, desktop.settings.animation_hz, slow_idle,
        ) {
            #[cfg(feature = "v8-callbacks")]
            if !changed && input.buttons.0 == 0 && let Some(group) = callback {
                desktop.service_v8_callback(group);
            }
            if let Some(pipeline) = &mut pipeline {
                pipeline.flush_pending(&mut desktop.ui.p);
            }
            if !changed && input.buttons.0 == 0 && pacer.quiet(now()) {
                if !animating && let Some(pipeline) = &mut pipeline {
                    pipeline.warm_background(&desktop);
                }
                if !animating && let Some((dev, renderer)) = gpu.as_mut() {
                    standby.poll(&desktop, dev, renderer, now());
                }
            }
            if crate::vm::active() {
                crate::vm::output(orbita_proto::vm::IDLE, 1);
            } else {
                core::hint::spin_loop();
            }
            #[cfg(feature = "test-kit")]
            charge(Part::Idle);
            continue;
        }
        if let Some((line, _, _)) = completed.filter(|(_, id, status)| id.is_none() || *status != 0) {
            desktop.notify(orbita_ui::shell::Notice::new("jobs", &line, orbita_ui::shell::Status::Info));
        }
        frame_input = deferred.or_else(|| user_input.then_some(input.time));
        let poll_time = match (response, frame_input) {
            (Some(a), Some(b)) => Some(a.min(b)),
            _ => response.or(frame_input),
        };
        input.time = now();
        input.fps = fps;
        input.cpu_ms = cpu_ms;
        input.gpu_ms = gpu_ms;

        let t0 = now();
        let stamp = FrameStamp::new(t0, poll_time);
        if raster::prepare_wallpaper(&mut desktop).is_some() { desktop.defer_wallpaper(); }
        if !logged_first && desktop.settings.look.animations {
            desktop.intro_start = Some(input.time);
        }
        let protected = desktop.sign_in_active();
        #[cfg(feature = "test-kit")]
        between::input(frame_input);
        #[cfg(feature = "test-source-input")]
        input_probe.record(enter_poll, stamp.started());
        #[cfg(feature = "test-win-input")]
        win_input.frame(stamp.started(), win_release);
        desktop.frame(&input);
        #[cfg(feature = "test-win-input")]
        {
            let approved = win_input.finish(|id| win_visible(&desktop, id));
            if cfg!(feature = "test-win-relayout") && approved {
                // Keep the release frame and normal input routing. Only the
                // next layout can run this confirmed application, once.
                pacer.invalidate();
            }
        }
        #[cfg(feature = "test-kit")]
        between::input(None);
        if canvas_active {
            // Layout may also queue a configure or release without a device poll.
            crate::abi::poll_canvas_input(&mut desktop, frame_input);
        }
        link_clock.presented(&mut desktop, input.time);
        if protected || desktop.sign_in_active() { input.clear_sign_in_input(); }
        // The full Settings workspace may accept a selection while the
        // current frame is already using the previous palette. Record the
        // new one on the next poll without waiting for an animation tick.
        if desktop.ui.theme.mode != desktop.settings.mode {
            pacer.invalidate();
        }
        animating = desktop.animating();
        if !animating && !changed && input.buttons.0 == 0 && pacer.quiet(now()) {
            if let Some(pipeline) = &mut pipeline {
                pipeline.warm_background(&desktop);
            }
        }
        #[cfg(feature = "screenshot-notice-pilot")]
        if let Some(key) = screenshot_notice_pending.take() {
            use orbita_ui::shell::{Notice, Status};
            // The modal may have been open arbitrarily long. Stamp this
            // notice only after the regular frame refreshes the UI clock.
            let lang = desktop.settings.language;
            desktop.notify(Notice::new(
                lang.text("Снимок экрана", "Screenshot"),
                lang.text("PNG скопирован в буфер обмена", "PNG copied to clipboard"),
                Status::Success,
            ).with_capture(key));
            println!("Orbita OS: screenshot pilot clipboard notice queued");
        }
        #[cfg(all(feature = "screenshot-notice-save-pilot", not(feature = "live-usb")))]
        if let Some(id) = desktop.take_screenshot_notice_save() {
            // SAFETY: this single-threaded desktop frame does not otherwise
            // hold a volume borrow. The bound capture is rechecked by ID.
            let volume = if gpu.is_none() { Some(unsafe { &mut *k.fs }) } else { None };
            match orbita_ui::screenshot::export::save_notice(&desktop, id, volume) {
                Ok(path) => println!("Orbita OS: screenshot notice saved to RAM: {path}"),
                Err(error) => println!("Orbita OS: screenshot notice save rejected: {error:?}"),
            }
        }
        let appearance = desktop.settings.appearance();
        if pipeline.is_some() {
            if let Some(change) = crate::appearance::commit(appearance) {
                raster::log_appearance(change);
            }
        } else {
            crate::appearance::publish(appearance);
        }
        let layout = desktop.settings.keyboard_layout;
        let session_active = desktop.session_keyboard_layout.active_position();
        if session_active != reported_session {
            reported_session = session_active;
            let id = desktop.session_keyboard_layout.active()
                .map_or("built-in", |candidate| candidate.id());
            println!("Orbita OS: keyboard session layout={id}");
        }
        if layout != reported_layout {
            reported_layout = layout;
            println!("Orbita OS: keyboard layout active={}", layout.label());
        }
        let t1 = now();
        let computed = native.as_mut().map(|canvas| {
            let (frame, atlas) = desktop.ui.p.frame_and_atlas();
            canvas.render(frame, atlas, native::submit)
        });
        if computed == Some(Outcome::Fallback) {
            // Retry this very frame on the CPU, with no stale damage history.
            native = None;
            active_renderer.set(Renderer::Firmware);
            soft = SoftRenderer::new(width, height);
            println!("Orbita OS: native VM composition declined, using CPU");
        }
        let updated = match gpu.as_mut() {
            Some((dev, r)) => {
                let cursor = desktop.ui.p.cursor_start();
                let (frame, atlas) = desktop.ui.p.frame_and_atlas();
                let updated = match r.render_with_pointer(dev, frame, atlas, cursor) {
                    Ok(()) => !r.stats.unchanged,
                    Err(e) => {
                        println!("Orbita OS: gpu frame error: {e}");
                        retire_gpu = true;
                        false
                    }
                };
                if updated {
                    let next = if r.stats.computed { Renderer::Vulkan } else { Renderer::Virgl };
                    if active_renderer.replace(next) != next {
                        println!("Orbita OS: display compositor={} scanout=virtio-gpu",
                            if r.stats.computed { "Vulkan/Venus" } else { "VirGL" });
                    }
                    dev.pointer_frames += u64::from(r.stats.pointer_only);
                    #[cfg(feature = "virgl-readback-smoke")]
                    {
                        dev.probe.inspect(&mut dev.gpu, dev.ctx, frame);
                        dev.check_pointer(r, frame, atlas, cursor);
                    }
                }
                if !logged_first && updated {
                    logged_first = true;
                    println!("Orbita OS: gui first frame on GPU, instances={} captures={} baked={} wall={:.0}ms bake={:.0}ms submit={:.0}ms", r.stats.instances, r.stats.captures, r.stats.baked, r.stats.wall_ms, r.stats.bake_ms, r.stats.submit_ms);
                }
                updated
            }
            None if native.is_some() => {
                if !logged_first && computed == Some(Outcome::Rendered) {
                    logged_first = true;
                    println!("Orbita OS: gui first frame on Vulkan (Orbita VM)");
                    if cfg!(feature = "phone") { println!("Orbita OS: phone shell ready"); }
                }
                computed == Some(Outcome::Rendered)
            }
            None if pipeline.is_some() => {
                present_ready!();
                pipeline.as_mut().unwrap().submit(&mut desktop, stamp);
                #[cfg(feature = "screenshot-notice-open-pilot")]
                if can_capture {
                    queued_viewer = desktop.take_screenshot_notice_open();
                }
                core::mem::take(&mut rendered)
            }
            None => {
                let frame = desktop.ui.p.frame();
                #[cfg(not(feature = "wallpaper-timing"))]
                let dmg = soft.render(frame, &desktop.ui.p.fonts.atlas, &mut back, width as usize);
                #[cfg(feature = "wallpaper-timing")]
                let (dmg, rebuilt) = {
                    let mut rebuilt = None;
                    let dmg = soft.render_with_cache_observer(
                        frame, &desktop.ui.p.fonts.atlas, &mut back, width as usize,
                        |key| rebuilt = Some((key, now())),
                    );
                    (dmg, rebuilt.map(|(key, end_cache)| (key, end_cache, now())))
                };
                if let Some(host) = outputs.as_mut().filter(|h| !h.direct_gop()) {
                    host.rows(&back, width, 0, &[], &dmg);
                    host.flush(now());
                } else {
                    present_gop(framebuffer, &back, width, &dmg);
                }
                #[cfg(feature = "screenshot-notice-open-pilot")]
                if let Some(id) = desktop.take_screenshot_notice_open() {
                    if let Some(preview) = desktop.screenshot_preview_for_notice(id) {
                        viewer.show(preview, framebuffer, &mut back, width, height);
                    }
                }
                #[cfg(feature = "wallpaper-timing")]
                if let Some((key, end_cache, end_composite)) = rebuilt {
                    let end_present = now();
                    println!(
                        "Orbita OS: wallpaper timing gop key={key:08x} width={width} height={height} ui_ms={:.2} cache_ms={:.2} compose_ms={:.2} present_ms={:.2}",
                        (t1 - t0) * 1000.0,
                        (end_cache - t1) * 1000.0,
                        (end_composite - end_cache) * 1000.0,
                        (end_present - end_composite) * 1000.0,
                    );
                }
                if !logged_first {
                    logged_first = true;
                    println!("Orbita OS: gui first frame (software)");
                    if cfg!(feature = "phone") { println!("Orbita OS: phone shell ready"); }
                }
                !dmg.is_empty()
            }
        };
        if direct && native.is_none() && logged_first && updated {
            core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
            crate::vm::output(orbita_proto::vm::PRESENT, 1);
        }
        let t2 = now();
        #[cfg(feature = "test-kit")]
        between::frame(updated, slow_idle, t0, t1, t2);
        if pipeline.is_none() && updated {
            timings.presented(stamp, t2);
            #[cfg(feature = "test-kit")]
            between::presented(stamp, t2);
            #[cfg(feature = "test-win-input")]
            if let Some(record) = win_input.presented(stamp.started(), t2, |id| win_visible(&desktop, id)) {
                orbita_platform::log_line_fmt(format_args!("{record}"));
            }
            #[cfg(feature = "test-source-input")]
            if let Some(record) = input_probe.presented(stamp.started(), t2) {
                orbita_platform::terminal_record_fmt(format_args!("{record}"));
            }
        }
        #[cfg(feature = "desktop-input-turn")]
        if button_turn.reserved() {
            // Submit the desktop frame first. A local slice can overlap
            // raster work without blocking the cursor or retiming the frame.
            // Layout owns hit testing, focus, capture and event ordering.
            // Never infer activation from raw input, even for the same PID.
            let routed = button.and_then(|edge| {
                if !canvas_active || protected || desktop.sign_in_active() || deferred.is_some() {
                    return None;
                }
                let down = edge.down;
                let (owner, window) = crate::abi::button_owner(&desktop, down, Some(frame_input?))?;
                Some(button_turn::Button { owner, window, down })
            });
            button_turn.after(routed, |_edge| {
                let starting_frame = pipeline.as_ref().is_some_and(|p| p.starting_frame(now()));
                #[cfg(feature = "desktop-usb-profile")]
                let entered = now();
                // SAFETY: layout and mailbox routing released their borrows.
                // The reserved poll is the only native admission this pass.
                let result = unsafe { crate::abi::poll_background(&mut *k.fs, starting_frame) };
                // Optional route proof only. This is not a client receipt.
                #[cfg(feature = "desktop-usb-profile")]
                if let Some(stamp) = frame_input {
                    orbita_platform::log_line_fmt(format_args!(
                        "button-turn: pid={} down={} to_poll_us={} poll_us={}",
                        _edge.owner, u8::from(_edge.down),
                        ((entered - stamp) * 1_000_000.) as u64,
                        ((now() - entered) * 1_000_000.) as u64,
                    ));
                }
                result
            });
        }
        let committed_wallpaper = desktop.committed_wallpaper();
        // The actual first composed preset is the baseline, not a reason to
        // rewrite a missing or malformed record on boot.
        persisted_wallpaper.get_or_insert(committed_wallpaper);

        cpu_ms = ((t1 - t0) * 1000.0) as f32;
        if pipeline.is_none() { gpu_ms = ((t2 - t1) * 1000.0) as f32; }
        frames_in_window += u32::from(updated);
        if t2 - window_start >= 0.5 {
            #[cfg(all(feature = "desktop-usb-hold", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
            crate::boot::packages::desktop::collect_archive((t2 * 1000.) as u64);
            #[cfg(feature = "desktop-tcp-reopen")]
            crate::abi::linux_window::collect_recent_program();
            #[cfg(feature = "desktop-tcp-retain")]
            crate::boot::packages::desktop::collect_client_pages((t2 * 1000.) as u64);
            fps = (frames_in_window as f64 / (t2 - window_start)) as f32;
            frames_in_window = 0;
            window_start = t2;
        }
        // Сводка рендера и небольшие записи профиля раз в пять секунд.
        if t2 - last_sync > 5.0 {
            let report = timings.close_interval(t2 - last_sync);
            last_sync = t2;
            let backend = if native.is_some() { "vm-vulkan" }
                else if direct { "vm-cpu" }
                else if gpu.is_some() { "virgl-submit" }
                else { "gop" };
            raster::report(pipeline.as_mut(), report, backend, fps, cpu_ms, gpu_ms);
            if let Some(host) = &mut outputs {
                host.report();
            }
            if let Some((dev, r)) = gpu.as_mut() {
                #[cfg(feature = "gpu-reset-smoke")]
                if logged_first && (!dev.gpu.has_venus_display() || active_renderer.get() == Renderer::Vulkan) {
                    println!("Orbita OS: requesting test GPU retirement");
                    retire_gpu = true;
                }
                let q = dev.gpu.take_queue_stats();
                let (wall_uploads, wall_reuses) = r.take_wall_changes();
                let uploads = core::mem::take(&mut dev.upload_drains);
                let throttles = core::mem::take(&mut dev.throttle_drains);
                let [drawn, skipped, pixels, uploaded] = dev.compositor.take_counters();
                if drawn != 0 || skipped != 0 {
                    println!("Orbita OS: Venus frames={drawn} unchanged={skipped} readback_pixels={pixels} texture_bytes={uploaded}");
                }
                let engine = if r.stats.computed { "venus" } else { "virgl" };
                let pointer_frames = core::mem::take(&mut dev.pointer_frames);
                println!(
                    "Orbita OS: {engine} queue guest_encode_ms={:.2} guest_submit_ms={:.2} guest_finish_ms={:.2} instances={} captures={} cmds={} kicks={} frame_drains={} upload_finish={} throttle_finish={} pressure_drains={} sync_drains={} vertex_bytes={} command_words={} capture_pixels={} blur_pixels={} wall_uploads={} wall_reuses={} ready_batches={} reused_buffers={} pointer_frames={pointer_frames}",
                    r.stats.encode_ms, r.stats.queue_ms, r.stats.finish_ms, r.stats.instances, r.stats.captures,
                    q.queued, q.kicks, q.frame_drains, uploads, throttles, q.pressure_drains, q.sync_drains,
                    r.stats.vertex_bytes, r.stats.command_words, r.stats.capture_pixels, r.stats.blur_pixels,
                    wall_uploads, wall_reuses,
                    q.ready_batches, q.reused_buffers,
                );
            }
            // The interval report may already hold COM1 on an AP. Enqueue
            // confirmations behind it only after the actual disk write.
            // Waiting for the UART here would block the next input poll.
            unsafe {
                if let Some((diskfs, disk, _)) = (*k.disk).as_mut() {
                    if !cfg!(feature = "live-usb")
                        && persisted_wallpaper != Some(committed_wallpaper)
                        && diskfs.write_file(
                            disk,
                            crate::disk::WALLPAPER_PATH,
                            &wallpaper_preference::encode(committed_wallpaper),
                        )
                    {
                        persisted_wallpaper = Some(committed_wallpaper);
                        raster::log_desktop(format_args!("Orbita OS: wallpaper saved={}", committed_wallpaper.key()));
                    }
                    let profile = profile::encode(&desktop.settings);
                    if !cfg!(feature = "live-usb") && profile != persisted_profile
                        && diskfs.write_file(disk, crate::disk::PROFILE_PATH, &profile) {
                        persisted_profile = profile;
                        println!("Orbita OS: desktop profile saved");
                    }
                    let value = desktop.settings.appearance();
                    if value != persisted_appearance
                        && diskfs.write_file(disk, crate::appearance::PATH, &crate::appearance::persist(value))
                    {
                        persisted_appearance = value;
                        raster::log_desktop(format_args!("Orbita OS: appearance saved"));
                    }
                    let preference = LayoutPreference { layout, shortcut: desktop.settings.layout_shortcut };
                    if !cfg!(feature = "live-usb") && preference != persisted_layout
                        && diskfs.write_file(disk, KEYBOARD_LAYOUT_PATH, &preference.encode())
                    {
                        persisted_layout = preference;
                        raster::log_desktop(format_args!("Orbita OS: keyboard layout saved={}", layout.label()));
                    }
                    #[cfg(all(feature = "keyboard-installed-persist", not(feature = "live-usb")))]
                    if let Some(saved) = desktop.take_installed_preference() {
                        use orbita_abi::keyboard_layout::preference::InstalledPreference;
                        let bytes = saved.encode();
                        let same = diskfs.read_file_checked(disk, InstalledPreference::PATH, InstalledPreference::SIZE)
                            .is_ok_and(|previous| previous.as_slice() == bytes);
                        if same || diskfs.write_file(disk, InstalledPreference::PATH, &bytes) {
                            raster::log_desktop(format_args!("Orbita OS: keyboard choice saved={}", saved.custom_id().unwrap_or("built-in")));
                        } else {
                            raster::log_desktop(format_args!("Orbita OS: keyboard choice save failed"));
                        }
                    }
                }
            }
        }
    }
}

/// Масштаб интерфейса под разрешение: на больших экранах элементы
/// крупнее, чтобы сохранить физический размер, как задумано в макете.
///
/// Принимает: размер экрана в пикселях. Возвращает: 1.0, 1.25, 1.5 или 2.0.
fn ui_scale(w: u32, h: u32) -> f32 {
    let short = w.min(h * 16 / 9).min(h * 2);
    match short {
        0..=1999 => 1.0,
        2000..=2399 => 1.25,
        2400..=3199 => 1.5,
        _ => 2.0,
    }
}

/// Копирует повреждённые области заднего буфера в GOP framebuffer.
fn present_gop(fb: &mut Framebuffer, back: &[u32], width: u32, damage: &[orbita_ui::Rect]) {
    present_gop_rows(fb, back, width, 0, damage);
}

fn present_gop_rows(fb: &mut Framebuffer, back: &[u32], width: u32, first: usize, damage: &[orbita_ui::Rect]) {
    let width = width as usize;
    if width == 0 { return; }
    let end = first + back.len() / width;
    for r in damage {
        let x0 = r.x.max(0.0) as usize;
        let y0 = (r.y as usize).max(first);
        let x1 = (r.right() as usize).min(width);
        let y1 = (r.bottom() as usize).min(end);
        if x0 >= x1 || y0 >= y1 { continue; }
        let start = (y0 - first) * width + x0;
        let stop = (y1 - first - 1) * width + x1;
        // SAFETY: only the BSP presents. GOP is mapped independently of
        // the RAM back buffers, with a 32-bit pixel format checked at boot.
        unsafe { fb.write_bgra_rect(x0, y0, &back[start..stop], width, x1 - x0); }
    }
}

// ------------------------------------------------------------------ заставка

// Keep the boot path allocation-free. Only the BSP owns the framebuffer.
mod launch;
pub(crate) use launch::splash_begin;

/// Poll the VM console after desktop initialization. Commands use the desktop's shell
/// and filesystem. EOF arrives as a graceful shutdown request from the machine.
fn vm_console(k: &KernelRefs, sys: &mut dyn SystemPort, line: &mut Vec<u8>, locked: bool) {
    use orbita_proto::vm::{CONSOLE, EXIT};
    static READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if !locked && !READY.swap(true, core::sync::atomic::Ordering::Relaxed) {
        let fs = unsafe { &mut *k.fs };
        let disk = unsafe { &mut *k.disk };
        let capacity = crate::vm::input(orbita_proto::vm::SECTORS);
        let last = capacity.checked_sub(1).is_some_and(|lba| {
            use orbita_fs::diskfs::SectorDevice;
            disk.as_mut().is_some_and(|(_, d, _)| d.read_sector(lba, &mut [0; 512]))
        });
        let report = format!("{}\nVulkan host adapter={}\nguest disk sectors={} bytes={} last_sector_read={}\nPCI assignment=none",
            crate::vm::cpu_report(), crate::vm::adapter(), capacity, u64::from(capacity)*512, last);
        let _ = fs.replace_file_path("/proc/vm.txt", report.as_bytes());
        for command in ["cat /proc/pci.txt", "cat /proc/vm.txt", "vmgpu"] {
            println!("orbita$ {command}");
            for row in sys.exec(command).lines { println!("{row}"); }
        }
        orbita_platform::log("orbita$ ");
    }
    if locked { line.clear(); }
    // Keep feeding frames even when a script continuously writes to stdin.
    for _ in 0..512 {
        let byte = crate::vm::input(CONSOLE);
        if locked && byte < 256 { continue; }
        match byte {
            u32::MAX => return,
            10 | 256 => {
                let command = core::str::from_utf8(line).unwrap_or("");
                if !command.trim().is_empty() {
                    for row in sys.exec(command).lines { println!("{row}"); }
                }
                line.clear();
                // Inputs are line-buffered by the host terminal. EOF flushes disk
                // state even when the last input line had no newline.
                if let Some((fs, disk, _)) = unsafe { &mut *k.disk } {
                    crate::disk::sync_ram_to_disk(fs, disk, unsafe { &mut *k.fs });
                }
                if byte == 256 { crate::vm::output(EXIT, 0); }
                orbita_platform::log("orbita$ ");
            }
            13 => {}
            byte if byte < 256 && line.len() < 4096 => line.push(byte as u8),
            _ => {}
        }
    }
}
