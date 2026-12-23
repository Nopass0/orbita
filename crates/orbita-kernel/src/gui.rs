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
use orbita_shell::{ShellEnvironment, ShellOutput, ShellRuntime};
use orbita_std::println;
mod raster;
pub(crate) use raster::log_desktop;
use orbita_ui::gfx::soft::SoftRenderer;
use orbita_ui::gfx::timing::{FrameStamp, FrameTimings};
use orbita_ui::input::keyboard_pointer::KeyboardPointer;
use orbita_ui::input::session_layouts::SessionLayouts;
use orbita_ui::input::layout_shortcut::{KeyboardLayout, LayoutModifiers, LayoutPreference, LayoutShortcut, ModifierEvent};
use orbita_ui::input::{FrameInput, Key, KeyEvent, MouseButtons};
use orbita_ui::system::{DirEntry, ExecOutput, SysInfo, SystemPort, WallClock};
use orbita_ui::{Desktop, Vec2};
use orbita_video::Framebuffer;
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc};

use crate::disk::{AhciSectorDisk, KEYBOARD_LAYOUT_PATH};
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
    pub disk: *mut Option<(OrbitaDiskFs, AhciSectorDisk, String)>,
}

/// [`SystemPort`] ядра: shell, файлы, сеть, часы RTC.
struct KernelPort {
    k: KernelRefs,
    runtime: ShellRuntime,
    info: SysInfo,
    // Only the render loop can publish a successfully initialized backend.
    virgl_active: Rc<Cell<bool>>,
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
    fn set_status(&mut self, _status: &str) {}
    fn clear(&mut self) {
        self.lines.clear();
        self.clear = true;
    }
}

impl KernelPort {
    fn execute_shell(&mut self, line: &str, preferences: Option<&mut orbita_ui::shell::Settings>) -> ExecOutput {
        let mut out = Collect { lines: Vec::new(), clear: false };
        // SAFETY: см. KernelRefs — однопоточно, ссылки только на время вызова.
        let (fs, env) = unsafe { (&mut *self.k.fs, &mut *self.k.env) };
        let mut host = unsafe {
            KernelShellHost {
                preferences,
                background: Some(false),
                process_engine: &mut *self.k.procs,
                net_stack: &mut *self.k.net,
                live_nic: &mut *self.k.nic,
                system_disk: (*self.k.disk).as_mut().map(|(fs, disk, _)| (fs, disk)),
            }
        };
        self.runtime.execute_line(env, fs, &mut out, &mut host, line);
        ExecOutput { lines: out.lines, clear: out.clear, status: env.last_status() }
    }
}

impl SystemPort for KernelPort {
    fn start_window(&mut self, name: &str, arg: Option<&str>, reserved: u64) -> Option<Result<u32, String>> {
        // Take literal arguments to the loader. A path containing spaces or
        // shell punctuation must never be evaluated as a command line.
        Some((|| {
            if !matches!(name, "terminal" | "editor" | "explorer" | "preferences" | "browser"
                | "about" | "monitor" | "calculator" | "settings" | "files" | "images" | "video") {
                return Err(String::from("Unknown window package"));
            }
            let ext = if cfg!(feature = "live-usb") { "orbexec" } else { "orbpkg" };
            let path = format!("/apps/{name}.{ext}");
            // SAFETY: window launches occur in desktop.frame on the BSP, outside
            // of the ABI and with no other live RAM volume borrow.
            let raw = unsafe { (&mut *self.k.fs).read_file_path(&path) }.map_err(|_| format!("Missing {path}"))?;
            let binary = orbita_process::OrbExec::parse(&raw).map_err(|_| format!("Invalid {path}"))?;
            if binary.name() != name { return Err(format!("Wrong package in {path}")); }
            let env = unsafe { &*self.k.env };
            let launch = orbita_process::startup::Startup::new(name, arg.into_iter(),
                env.vars().iter().map(|(k,v)| (k.as_str(),v.as_str())))?;
            let net = unsafe { (&*self.k.net).summary() };
            crate::abi::start_background(name, net, binary.payload(), launch, Some(reserved))
        })())
    }

    fn info(&self) -> SysInfo {
        let mut info = self.info.clone();
        if self.virgl_active.get() {
            info.gpu = String::from("virtio-gpu (виртуальный адаптер)");
            info.renderer = String::from("GPU · virgl · OpenGL хоста");
        }
        info
    }

    fn exec(&mut self, line: &str) -> ExecOutput {
        self.execute_shell(line, None)
    }

    fn exec_session(&mut self, cwd: &mut String, line: &str, settings: &mut orbita_ui::shell::Settings) -> ExecOutput {
        // SAFETY: the foreground shell owns this environment until the call returns.
        unsafe { (*self.k.env).swap_cwd(cwd) };
        let output = self.execute_shell(line, Some(settings));
        unsafe { (*self.k.env).swap_cwd(cwd) };
        output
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

    fn cwd(&self) -> String {
        unsafe { String::from((*self.k.env).cwd()) }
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
        unsafe { (*self.k.fs).read_file_path(path).map_err(|e| format!("{e:?}")) }
    }

    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let fs = unsafe { &mut *self.k.fs };
        fs.replace_file_path(path, data).map_err(|e| format!("{e:?}"))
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
fn seed_home(fs: &mut MemoryVolume, mirror: &mut orbita_fs::mirror::RamMirror) {
    for d in ["Проекты", "Документы", "Загрузки", "Изображения", "Рабочий стол"] {
        let dir = format!("/home/user/{d}");
        let _ = fs.create_dir_all(&dir);
        let keep = format!("{dir}/.keep");
        if fs.read_file_path(&keep).is_err() {
            let _ = fs.create_file_path(&keep, b"");
        }
    }
    // A reproducible factory photo need not stall boot with a disk write.
    // Subsequent edits change its generation and are mirrored as usual.
    orbita_ui::shell::wallpaper::sample::install(
        fs, mirror, include_bytes!(concat!(env!("OUT_DIR"), "/legacy-alpine.png")),
    );
    let files: [(&str, &[u8]); 5] = [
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
            let _ = fs.create_file_path(path, data);
        }
    }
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

static TSC_HZ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Монотонное время в секундах по откалиброванному TSC.
pub(crate) fn now_s() -> f64 {
    let hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    if hz > 0.0 { rdtsc() as f64 / hz } else { 0.0 }
}

pub(crate) fn init_clock() {
    TSC_HZ.store(calibrate_tsc().to_bits(), core::sync::atomic::Ordering::Relaxed);
}

fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Калибрует частоту TSC по каналу 2 PIT (1 193 182 Гц).
///
/// Прерывания таймера в ядре пока замаскированы, поэтому опираться на
/// счётчик тиков нельзя: PIT канал 2 опрашивается через порт 0x61 без
/// прерываний — классический способ BIOS/Linux. Меряем 50 мс, берём
/// лучший из трёх замеров.
fn calibrate_tsc() -> f64 {
    use orbita_arch_x86_64::io::Port;
    const PIT_HZ: f64 = 1_193_182.0;
    const COUNT: u16 = 59_659; // ≈ 50 мс
    let mut best = 0.0f64;
    for _ in 0..3 {
        let mut p61 = Port::<u8>::new(0x61);
        let mut cmd = Port::<u8>::new(0x43);
        let mut ch2 = Port::<u8>::new(0x42);
        let hz = unsafe {
            let v = p61.read();
            p61.write((v & 0xFD) | 0x01); // gate on, динамик выключен
            cmd.write(0xB0); // канал 2, lo/hi, режим 0
            ch2.write((COUNT & 0xFF) as u8);
            ch2.write((COUNT >> 8) as u8);
            let v = p61.read();
            p61.write(v & 0xFE);
            p61.write(v | 0x01); // перезапуск счёта
            let t0 = rdtsc();
            let mut guard = 0u64;
            while p61.read() & 0x20 == 0 && guard < 200_000_000 {
                guard += 1;
            }
            let t1 = rdtsc();
            (t1 - t0) as f64 * PIT_HZ / COUNT as f64
        };
        if hz > best {
            best = hz;
        }
    }
    if best < 1.0e8 { 2.0e9 } else { best }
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
    fn create_resource(&mut self, d: ResourceDesc) -> Result<u32, String> {
        self.gpu
            .resource_create_3d(self.ctx, Resource3d { target: d.target, format: d.format, bind: d.bind, width: d.width, height: d.height })
            .map_err(err)
    }
    fn destroy_resource(&mut self, res: u32) -> Result<(), String> {
        self.gpu.resource_unref(res).map_err(err)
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
fn init_virgl(pci: &PciInventory) -> Option<(VirglDevice, u32, u32)> {
    let Some(dev) = pci.devices().iter().find(|d| d.virtio_device_type == Some(VirtioDeviceType::Gpu)) else {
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
    println!("Orbita OS: {}", gpu.describe());
    let mut venus = false;
    let mut inspected = 0;
    if gpu.virgl {
        for i in 0..gpu.num_capsets.min(MAX_CAPSET_INFO_REQUESTS) {
            match gpu.capset_info(i) {
                Ok((id, version, size)) => {
                    inspected += 1;
                    venus |= is_venus_capset(id);
                    println!("Orbita OS: virtio-gpu capset index={i} id={id} version={version} bytes={size}");
                }
                Err(GpuError::Device(status)) => {
                    println!("Orbita OS: virtio-gpu capset index={i} rejected ({status:#x})");
                }
                Err(e) => {
                    println!("Orbita OS: virtio-gpu capset query stopped: {e:?}");
                    // A transport timeout can leave outstanding queue ownership.
                    // Do not submit a subsequent context command through it.
                    core::mem::forget(gpu);
                    return None;
                }
            }
        }
    }
    println!("Orbita OS: virtio-gpu capabilities capsets={inspected}/{} offered={:#x} venus={:?} vulkan_backend=unimplemented",
        gpu.num_capsets, gpu.offered_features, venus_prerequisites(gpu.offered_features, venus));
    if !gpu.virgl {
        println!("Orbita OS: 2D-only virtio-gpu; using GOP");
        core::mem::forget(gpu);
        return None;
    }
    let (w, h) = gpu.display_info().ok().and_then(|v| v.first().copied()).unwrap_or((1280, 800));
    println!("Orbita OS: virgl display {}x{}", w, h);
    if let Err(e) = gpu.ctx_create(1, "orbita-ui") {
        println!("Orbita OS: virgl ctx_create failed: {e:?}");
        core::mem::forget(gpu);
        return None;
    }
    println!("Orbita OS: virgl context ready");
    Some((VirglDevice {
        gpu, ctx: 1, frames_since_sync: 0, backing_upload_pending: false,
        upload_drains: 0, throttle_drains: 0, pointer_frames: 0,
        #[cfg(feature = "virgl-readback-smoke")]
        probe: ReadbackProbe::default(),
    }, w, h))
}

// ------------------------------------------------------------------ клавиатура

/// Декодер PS/2 set 1 → события `orbita-ui` (модификаторы, раскладка RU/EN).
struct KeyDecoder {
    ext: bool,
    mods: LayoutModifiers,
}

const RU_LOWER: &[(u8, char)] = &[
    (0x10, 'й'), (0x11, 'ц'), (0x12, 'у'), (0x13, 'к'), (0x14, 'е'), (0x15, 'н'), (0x16, 'г'), (0x17, 'ш'),
    (0x18, 'щ'), (0x19, 'з'), (0x1A, 'х'), (0x1B, 'ъ'), (0x1E, 'ф'), (0x1F, 'ы'), (0x20, 'в'), (0x21, 'а'),
    (0x22, 'п'), (0x23, 'р'), (0x24, 'о'), (0x25, 'л'), (0x26, 'д'), (0x27, 'ж'), (0x28, 'э'), (0x2C, 'я'),
    (0x2D, 'ч'), (0x2E, 'с'), (0x2F, 'м'), (0x30, 'и'), (0x31, 'т'), (0x32, 'ь'), (0x33, 'б'), (0x34, 'ю'),
    (0x29, 'ё'),
];

impl KeyDecoder {
    fn new() -> KeyDecoder {
        KeyDecoder { ext: false, mods: LayoutModifiers::default() }
    }

    /// Обрабатывает байт: добавляет события и набранный текст.
    fn feed(&mut self, sc: u8, keys: &mut Vec<KeyEvent>, text: &mut String, layout: &mut KeyboardLayout, external: &mut SessionLayouts, shortcut: LayoutShortcut) {
        if sc == 0xE0 {
            self.ext = true;
            return;
        }
        let down = sc & 0x80 == 0;
        let code = sc & 0x7F;
        let ext = core::mem::replace(&mut self.ext, false);
        match self.mods.feed_with_shortcut(ext, code, down, shortcut) {
            ModifierEvent::SwitchLayout => {
                if external.active().is_some() {
                    external.use_builtin();
                } else {
                    *layout = layout.next();
                }
                return;
            }
            ModifierEvent::Handled => return,
            ModifierEvent::Other => {}
        }
        let mods = self.mods.logical();
        let key = if ext {
            match code {
                0x48 => Some(Key::Up),
                0x50 => Some(Key::Down),
                0x4B => Some(Key::Left),
                0x4D => Some(Key::Right),
                0x47 => Some(Key::Home),
                0x4F => Some(Key::End),
                0x49 => Some(Key::PageUp),
                0x51 => Some(Key::PageDown),
                0x53 => Some(Key::Delete),
                0x1C => Some(Key::Enter),
                0x5B | 0x5C => Some(Key::Super),
                _ => None,
            }
        } else {
            match code {
                0x01 => Some(Key::Escape),
                0x0E => Some(Key::Backspace),
                0x0F => Some(Key::Tab),
                0x1C => Some(Key::Enter),
                0x39 => Some(Key::Space),
                0x3B..=0x44 => Some(Key::F(code - 0x3A)),
                0x57 => Some(Key::F(11)),
                0x58 => Some(Key::F(12)),
                // Ctrl suppresses text below. Preserve the physical minus
                // and equals keys so applications can handle Ctrl+- and
                // Ctrl++ (Shift+=) just like the alphanumeric shortcuts.
                _ => crate::console::map_scancode_set1(code, false)
                    .filter(|&c| c.is_ascii_alphanumeric() || (mods.ctrl && matches!(c, '-' | '=')))
                    .map(Key::Char),
            }
        };
        if let Some(k) = key {
            keys.push(KeyEvent { key: k, down, mods });
        }
        if !down || mods.ctrl || mods.alt || ext {
            return;
        }
        if let Some(ch) = external.active().and_then(|candidate| candidate.text_for_set1(code, mods.shift)) {
            text.push(ch);
            return;
        }
        if code == 0x39 {
            text.push(' ');
            return;
        }
        if *layout == KeyboardLayout::Russian {
            if let Some((_, c)) = RU_LOWER.iter().find(|(s, _)| *s == code) {
                let c = if mods.shift { c.to_uppercase().next().unwrap_or(*c) } else { *c };
                text.push(c);
                return;
            }
        }
        if let Some(c) = crate::console::map_scancode_set1(code, mods.shift) {
            if !c.is_control() {
                text.push(c);
            }
        }
    }
}

// ------------------------------------------------------------------ сеть

/// Один круг обслуживания сети (то же, что делал текстовый цикл).
fn service_network(
    k: &KernelRefs,
    dhcp_started: &mut bool,
    dhcp_logged: &mut bool,
    dhcp6_started: &mut bool,
    dhcp6_logged: &mut bool,
) {
    let (net, nic) = unsafe { (&mut *k.net, &mut *k.nic) };
    let Some(nic) = nic.as_mut() else { return };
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
    net.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
}

// ------------------------------------------------------------------ цикл

/// Запускает графический рабочий стол. Не возвращается.
pub(crate) fn run(
    k: KernelRefs,
    pci: &PciInventory,
    framebuffer: &mut Framebuffer,
    quantum_hz: u64,
    cpus: u32,
    session_layout: SessionLayouts,
    memory: String,
) -> ! {
    println!("Orbita OS: gui starting (orbita-ui design system)");
    let _ = quantum_hz;
    let tsc_hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    println!("Orbita OS: tsc {} MHz", (tsc_hz / 1.0e6) as u64);
    let now = || rdtsc() as f64 / tsc_hz;

    let virgl = init_virgl(pci);
    let virgl_size = virgl.as_ref().map(|(_, w, h)| (*w, *h));
    let virgl_active = Rc::new(Cell::new(false));
    let info = SysInfo {
        os: String::from("Orbita OS 0.1.0"),
        machine: String::from("x86_64 UEFI"),
        cpus,
        memory,
        gpu: String::from("UEFI GOP"),
        renderer: String::from("программный (CPU)"),
        hostname: String::from("orbita"),
    };
    let port = KernelPort { k, runtime: ShellRuntime::new(), info, virgl_active: virgl_active.clone() };
    let mut mirror = orbita_fs::mirror::RamMirror::default();
    unsafe {
        seed_home(&mut *k.fs, &mut mirror);
        if let Err(e) = orbita_ui::shell::resources::install(&mut *k.fs) {
            println!("Orbita OS: UI resources unavailable {e:?}");
        }
        let env = &mut *k.env;
        if env.cwd() == "/" {
            env.set_cwd("/home/user");
        }
    }
    let mut desktop = Desktop::new(Box::new(port));
    let mut shell_design = orbita_shell::design::Design::new("shell").unwrap();
    desktop.session_keyboard_layout = session_layout;
    #[cfg(all(feature = "keyboard-installed-persist", not(feature = "live-usb")))]
    {
        desktop.installed_layout_persistence = true;
    }
    let mut persisted_appearance = crate::appearance::current().appearance;
    desktop.settings.set_appearance(persisted_appearance);

    use orbita_ui::shell::wallpaper::preference as wallpaper_preference;
    let mut persisted_wallpaper = None;
    if !cfg!(feature = "live-usb") {
        // Like keyboard restore below, before any other disk use by the desktop.
        if let Some((diskfs, disk, _)) = unsafe { (*k.disk).as_mut() } {
            if let Some(wallpaper) = diskfs
                .read_file_limited(disk, crate::disk::WALLPAPER_PATH, wallpaper_preference::RECORD_BYTES)
                .and_then(|bytes| wallpaper_preference::decode(&bytes))
            {
                // Keep this a request: the renderer still verifies the bundled image.
                desktop.settings.wallpaper = wallpaper;
            }
        }
    }


    // SAFETY: no other user of KernelRefs holds a reference to the disk
    // during desktop setup. Live boots have no persistent storage.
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

    let mut tablet = pci
        .devices()
        .iter()
        .find(|d| d.virtio_device_type == Some(VirtioDeviceType::Input))
        .and_then(|d| VirtioTablet::init(d).ok());
    #[cfg(feature = "live-usb")]
    let mut usb_cursor: Option<Vec2> = None;
    #[cfg(feature = "live-usb")]
    let mut last_tablet = None;
    #[cfg(feature = "live-usb")]
    let usb_mouse = crate::usb::has_mouse();
    #[cfg(not(feature = "live-usb"))]
    let usb_mouse = false;
    println!("Orbita OS: pointer = {}", if tablet.is_some() { "virtio-tablet" }
        else if usb_mouse { "USB HID mouse" } else { "PS/2 keyboard fallback (Ctrl+Alt)" });

    let mut gpu = match virgl {
        Some((mut dev, w, h)) => match GpuRenderer::new(&mut dev, w, h, &desktop.ui.p.fonts.atlas) {
            Ok(mut r) => {
                r.clock = Some(now_s);
                println!("Orbita OS: gui renderer = virgl GPU {}x{}", w, h);
                Some((dev, r))
            }
            Err(e) => {
                println!("Orbita OS: virgl renderer init failed: {e} — программный режим");
                core::mem::forget(dev);
                None
            }
        },
        None => None,
    };
    #[cfg(all(feature = "screenshot-notice-save-pilot", not(feature = "live-usb")))]
    desktop.enable_screenshot_notice_save(gpu.is_none());
    #[cfg(feature = "screenshot-notice-open-pilot")]
    desktop.enable_screenshot_notice_open(gpu.is_none());
    let (mut width, mut height) = if gpu.is_some() { virgl_size } else { None }
        .unwrap_or_else(|| (framebuffer.width() as u32, framebuffer.height() as u32));
    let mut soft = SoftRenderer::new(width, height);
    if gpu.is_none() && (width, height) == (1920, 1080) && ui_scale(width, height) == 1.0 {
        use orbita_ui::{shell::wallpaper, tokens::DARK};
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/wallpaper"));
        let len = width as usize * height as usize * 4;
        if let Ok(raw) = miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, len) {
            if raw.len() == len {
                let key = wallpaper::cache_key(&DARK, wallpaper::Wallpaper::WallA, width, height, true);
                let pixels = raw.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect();
                soft.seed_static_cache(key, pixels);
            }
        }
    }
    let mut pipeline = if gpu.is_none() {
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
    #[cfg(feature = "screenshot-notice-pilot")]
    let mut screenshot_notice_pending = None;
    let mut fps = 0.0f32;
    let mut frames_in_window = 0u32;
    let mut window_start = now();
    let mut cpu_ms = 0.0f32;
    let mut gpu_ms = 0.0f32;
    let mut last_sync = now();
    let mut mirrored = 0;
    let mut dhcp_started = false;
    let mut dhcp_logged = false;
    let mut dhcp6_started = false;
    let mut dhcp6_logged = false;
    let mut logged_first = false;
    let mut last_display_check = now();
    let mut pacer = orbita_ui::anim::FramePacer::default();
    let mut standby = raster::IdleWallpaper::default();
    let mut drag_batch = orbita_ui::gfx::timing::DragBatch::default();
    let mut timings = FrameTimings::default();
    let mut pointer = None;
    let mut frame_input = None;
    let mut animating = true;
    let mut rendered = false;
    use orbita_hw::audio;
    let mut audible = None;
    let mut next_pcm_poll = 0.0;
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
            if let Some((updated, elapsed, stamp)) = pipeline.as_mut().and_then(|p| p.present(framebuffer)) {
                if updated { timings.presented(stamp, now()); }
                if !logged_first {
                    println!("Orbita OS: gui first frame (software) async AP");
                    logged_first = true;
                }
                gpu_ms = elapsed;
                rendered |= updated;
            }
        };
    }

    loop {
        present_ready!();
        let enabled = desktop.settings.sounds && desktop.settings.volume > 0.;
        let audio_now = now();
        if audio_now >= next_pcm_poll {
            crate::drivers::pcm_poll(if enabled { desktop.settings.volume } else { 0. });
            next_pcm_poll = audio_now + 0.005;
        }
        if audible != Some(enabled) {
            // PID zero is reserved for system audio. A PC speaker has no
            // reliable volume control, so stay silent without a PCM output.
            crate::drivers::pcm_clear(0);
            if enabled {
                for chunk in audio::cue(audible.is_none()).chunks(8192) {
                    if !crate::drivers::pcm_push(0, audio::CUE_RATE, chunk) { break; }
                }
            }
            audible = Some(enabled);
        }
        service_network(
            &k,
            &mut dhcp_started,
            &mut dhcp_logged,
            &mut dhcp6_started,
            &mut dhcp6_logged,
        );

        // Окно QEMU сменило размер — подстраиваем разрешение (любой экран).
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
                            }
                            Err(e) => println!("Orbita OS: resize failed: {e}"),
                        }
                    }
                }
            }
        }
        let scale = ui_scale(width, height);
        let mut input = FrameInput { width, height, scale, time: now(), ..Default::default() };
        let layout_shortcut = desktop.settings.layout_shortcut;
        #[cfg(feature = "screenshot-notice-open-pilot")]
        let layout_shortcut = if viewer.active() { LayoutShortcut::Disabled } else { layout_shortcut };
        let keyboard_input = pacer.poll_keyboard(input.time, || {
            let Some(sc) = poll_ps2_data() else { return false };
            keys.feed(sc, &mut input.keys, &mut input.text, &mut desktop.settings.keyboard_layout, &mut desktop.session_keyboard_layout, layout_shortcut);
            true
        });
        #[cfg(feature = "live-usb")]
        let usb = crate::usb::poll(input.time);
        #[cfg(feature = "live-usb")]
        for &sc in &usb.keys {
            keys.feed(sc, &mut input.keys, &mut input.text, &mut desktop.settings.keyboard_layout, &mut desktop.session_keyboard_layout, layout_shortcut);
        }
        input.mods = keys.mods.logical();
        if let Some(t) = tablet.as_mut() {
            let s = t.poll();
            // Указатель — в логических пикселях интерфейса.
            input.mouse = Some(Vec2::new(s.x * width as f32 / scale, s.y * height as f32 / scale));
            input.buttons = MouseButtons(s.buttons);
            input.wheel = Vec2::new(0.0, -(s.wheel as f32) * 48.0);
            #[cfg(feature = "live-usb")]
            {
                let sample = (s.x, s.y, s.buttons);
                if last_tablet != Some(sample) { usb_cursor = None; }
                last_tablet = Some(sample);
            }
        } else {
            #[cfg(feature = "live-usb")]
            if !usb.mouse { keyboard_pointer.apply(&mut input); }
            #[cfg(not(feature = "live-usb"))]
            keyboard_pointer.apply(&mut input);
        }
        #[cfg(feature = "live-usb")]
        if usb.mouse {
            let w = width as f32 / scale;
            let h = height as f32 / scale;
            if tablet.is_none() || usb.dx != 0 || usb.dy != 0 || usb.buttons != 0 || usb.wheel != 0 {
                let p = usb_cursor.get_or_insert_with(|| input.mouse.unwrap_or(Vec2::new(w * 0.5, h * 0.5)));
                p.x = (p.x + usb.dx as f32 / scale).clamp(0., (w - 1.).max(0.));
                p.y = (p.y + usb.dy as f32 / scale).clamp(0., (h - 1.).max(0.));
            }
            if let Some(p) = usb_cursor { input.mouse = Some(p); }
            input.buttons.0 |= usb.buttons;
            input.wheel.y -= usb.wheel as f32 * 48.;
        } else {
            usb_cursor = None;
        }
        #[cfg(feature = "screenshot-notice-open-pilot")]
        if viewer.route(&input, framebuffer, &mut back) { continue; }
        #[cfg(feature = "screenshot-preview")]
        if gpu.is_none() && logged_first && screenshot.route(
            &mut input, framebuffer, &mut back,
            |clean_input, fb, scene| {
                desktop.frame_without_cursor(clean_input);
                let frame = desktop.ui.p.frame();
                let damage = soft.render(frame, &desktop.ui.p.fonts.atlas, scene, clean_input.width as usize);
                present_gop(fb, scene, clean_input.width, &damage);
            },
        ) {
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
        // No desktop borrow survives across the native quantum.
        // The first layout establishes the physical viewport. Mounting a
        // fast native view before that would position it for 1280x800.
        let completed = if pointer.is_some() {
            let starting_frame = pipeline.as_ref().is_some_and(|p| p.starting_frame(now()));
            unsafe { crate::abi::poll_background(&mut *k.fs, starting_frame) }
        } else { None };
        present_ready!();
        // SAFETY: the ABI released the RAM volume before returning. Native
        // window mounting does not call into the shell or SystemPort.
        let mounted = crate::abi::mount_workspace(&mut desktop);
        let (window_changed, response) = crate::abi::sync_windows(
            &mut desktop, completed.as_ref().and_then(|(_, id, _)| *id), unsafe { &mut *k.fs },
            frame_input.take(),
        );
        // SAFETY: no process or SystemPort call borrows the RAM volume here.
        // Only revisions and per-file generations are compared for a stable design.
        let design_changed = desktop.refresh_designs(&mut shell_design, unsafe { &*k.fs });
        // Keep block transfers moving while the renderer skips idle frames.
        // SAFETY: neither the ABI nor the design loader retains a volume borrow.
        #[cfg(feature = "live-usb")]
        crate::live::session::Session::poll(&mut usb_session, unsafe { &*k.fs }, &mut desktop, now());
        let state = (input.mouse, input.buttons.0, width, height);
        let user_input = pointer.is_some_and(|(mouse, buttons, _, _)| {
            mouse != input.mouse || buttons != input.buttons.0
        }) || keyboard_input || input.wheel.y != 0.0 || !input.keys.is_empty() || !input.text.is_empty();
        let dirty = raster::take_redraw() || design_changed || window_changed || mounted || completed.is_some();
        present_ready!();
        // Preserve the last recorded pointer until the next layout. A
        // release carries its own final delta and always bypasses this gate.
        let backlogged = pipeline.as_ref().is_some_and(|p| p.backlogged());
        let motion_only = backlogged && !dirty && response.is_none()
            && !keyboard_input && input.keys.is_empty() && input.text.is_empty()
            && input.wheel.x == 0. && input.wheel.y == 0.
            && input.mouse.is_some() && input.buttons.0 == MouseButtons::LEFT
            && pointer.is_some_and(|(mouse, buttons, w, h)| mouse != input.mouse
                && buttons == input.buttons.0 && (w, h) == (width, height))
            && desktop.ui.theme.mode == desktop.settings.mode && desktop.dragging_window();
        if drag_batch.defer(input.time, motion_only, backlogged) {
            core::hint::spin_loop();
            continue;
        }
        let deferred = drag_batch.take();
        let changed = dirty || pointer != Some(state) || user_input || deferred.is_some();
        pointer = Some(state);
        if !pacer.due(now(), changed, animating) {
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
                crate::abi::warm_launch();
            }
            core::hint::spin_loop();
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
        desktop.frame(&input);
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
        let updated = match gpu.as_mut() {
            Some((dev, r)) => {
                let cursor = desktop.ui.p.cursor_start();
                let frame: *const orbita_ui::gfx::Frame = desktop.ui.p.frame();
                // SAFETY: кадр не меняется до следующего Desktop::frame.
                let frame = unsafe { &*frame };
                let updated = match r.render_with_pointer(dev, frame, &mut desktop.ui.p.fonts.atlas, cursor) {
                    Ok(()) => true,
                    Err(e) => {
                        println!("Orbita OS: gpu frame error: {e}");
                        false
                    }
                };
                if updated {
                    dev.pointer_frames += u64::from(r.stats.pointer_only);
                    #[cfg(feature = "virgl-readback-smoke")]
                    {
                        dev.probe.inspect(&mut dev.gpu, dev.ctx, frame);
                        dev.check_pointer(r, frame, &mut desktop.ui.p.fonts.atlas, cursor);
                    }
                }
                if !logged_first && updated {
                    virgl_active.set(true);
                    logged_first = true;
                    println!("Orbita OS: gui first frame on GPU, instances={} captures={} baked={} wall={:.0}ms bake={:.0}ms submit={:.0}ms", r.stats.instances, r.stats.captures, r.stats.baked, r.stats.wall_ms, r.stats.bake_ms, r.stats.submit_ms);
                }
                updated
            }
            None if pipeline.is_some() => {
                present_ready!();
                pipeline.as_mut().unwrap().submit(&mut desktop, stamp);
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
                present_gop(framebuffer, &back, width, &dmg);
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
                }
                !dmg.is_empty()
            }
        };
        let t2 = now();
        if pipeline.is_none() && updated { timings.presented(stamp, t2); }
        let committed_wallpaper = desktop.committed_wallpaper();
        // The actual first composed preset is the baseline, not a reason to
        // rewrite a missing or malformed record on boot.
        persisted_wallpaper.get_or_insert(committed_wallpaper);

        cpu_ms = ((t1 - t0) * 1000.0) as f32;
        if pipeline.is_none() { gpu_ms = ((t2 - t1) * 1000.0) as f32; }
        frames_in_window += u32::from(updated);
        if t2 - window_start >= 0.5 {
            fps = (frames_in_window as f64 / (t2 - window_start)) as f32;
            frames_in_window = 0;
            window_start = t2;
        }
        // Изменённые файлы — на диск раз в 5 секунд.
        if t2 - last_sync > 5.0 {
            let report = timings.close_interval(t2 - last_sync);
            last_sync = t2;
            raster::report(pipeline.as_mut(), report, gpu.is_some(), fps, cpu_ms, gpu_ms);
            if let Some((dev, r)) = gpu.as_mut() {
                let q = dev.gpu.take_queue_stats();
                let (wall_uploads, wall_reuses) = r.take_wall_changes();
                let uploads = core::mem::take(&mut dev.upload_drains);
                let throttles = core::mem::take(&mut dev.throttle_drains);
                let pointer_frames = core::mem::take(&mut dev.pointer_frames);
                println!(
                    "Orbita OS: virgl queue guest_encode_ms={:.2} guest_submit_ms={:.2} guest_finish_ms={:.2} instances={} captures={} cmds={} kicks={} frame_drains={} upload_finish={} throttle_finish={} pressure_drains={} sync_drains={} vertex_bytes={} command_words={} capture_pixels={} blur_pixels={} wall_uploads={} wall_reuses={} ready_batches={} reused_buffers={} pointer_frames={pointer_frames}",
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
                    mirror.begin(&*k.fs, crate::disk::SYNCED_TREES, crate::disk::generic_sync_path);
                }
            }
        }
        // Bound background I/O to one changed file per iteration. In
        // particular a burst of saves should not block the next input poll.
        if mirror.pending() {
            // SAFETY: the desktop owns both adapters between quanta.
            if let Some((diskfs, disk, _)) = unsafe { (*k.disk).as_mut() } {
                mirror.step(unsafe { &*k.fs }, |path, bytes| {
                    if diskfs.read_file(disk, path).as_deref() == Some(bytes) { return true; }
                    let ok = diskfs.write_file(disk, path, bytes);
                    if ok { mirrored += 1; }
                    ok
                });
                if !mirror.pending() && mirrored > 0 {
                    raster::log_desktop(format_args!("Orbita OS: vfs sync wrote {mirrored} file(s) to disk"));
                    mirrored = 0;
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
