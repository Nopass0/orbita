//! Рабочий стол Orbita (дизайн-система `orbita-ui`) в ядре.
//!
//! Главный цикл графического режима:
//!
//! ```mermaid
//! flowchart TD
//!     N[сеть: DHCP, e1000, TCP-эхо] --> I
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

use alloc::boxed::Box;
use alloc::collections::VecDeque;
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
use orbita_ui::gfx::soft::SoftRenderer;
use orbita_ui::input::keyboard_pointer::KeyboardPointer;
use orbita_ui::input::{FrameInput, Key, KeyEvent, Modifiers, MouseButtons};
use orbita_ui::system::{DirEntry, ExecOutput, SysInfo, SystemPort, WallClock};
use orbita_ui::{Desktop, Vec2};
use orbita_video::Framebuffer;
use orbita_virgl::display::{ResizeRequest, fit_scanout};
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc};

use crate::disk::{SystemDisk, sync_ram_to_disk};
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
    pub nic: *mut Option<orbita_hw::E1000>,
    pub disk: *mut Option<(OrbitaDiskFs, SystemDisk, String)>,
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

impl SystemPort for KernelPort {
    fn info(&self) -> SysInfo {
        let mut info = self.info.clone();
        if self.virgl_active.get() {
            info.gpu = String::from("virtio-gpu (виртуальный адаптер)");
            info.renderer = String::from("GPU · virgl · OpenGL хоста");
        }
        info
    }

    fn exec(&mut self, line: &str) -> ExecOutput {
        let mut out = Collect { lines: Vec::new(), clear: false };
        // SAFETY: см. KernelRefs — однопоточно, ссылки только на время вызова.
        let (fs, env) = unsafe { (&mut *self.k.fs, &mut *self.k.env) };
        let mut host = unsafe {
            KernelShellHost { process_engine: &mut *self.k.procs, net_stack: &mut *self.k.net, live_nic: &mut *self.k.nic }
        };
        self.runtime.execute_line(env, fs, &mut out, &mut host, line);
        ExecOutput { lines: out.lines, clear: out.clear, status: env.last_status() }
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

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        unsafe { (*self.k.fs).create_dir_all(path).map_err(|e| format!("{e:?}")) }
    }

    fn disk_usage(&mut self) -> (u64, u64) {
        let s = unsafe { (*self.k.fs).space_stats() };
        (s.total_bytes().saturating_sub(s.available_bytes()), s.total_bytes())
    }

    fn clock(&self) -> Option<WallClock> {
        Some(read_rtc())
    }

    fn network(&self) -> String {
        let net = unsafe { &*self.k.net };
        let iface = net
            .interfaces
            .iter()
            .find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)
            .map(|i| i.summary())
            .unwrap_or_default();
        if iface.is_empty() { String::from("нет сети") } else { format!("e1000 · {iface}") }
    }
}

/// Создаёт домашнюю папку пользователя, если её ещё нет.
///
/// `/home` синхронизируется на диск OrbitaFS (см. `disk::SYNCED_TREES`), но
/// пустые каталоги при синхронизации не сохраняются — поэтому в каждой
/// папке лежит скрытый `.keep`. Существующие файлы не перезаписываются,
/// поэтому изменения пользователя переживают перезагрузку.
fn seed_home(fs: &mut MemoryVolume) {
    for d in ["Проекты", "Документы", "Загрузки", "Изображения", "Рабочий стол"] {
        let dir = format!("/home/user/{d}");
        let _ = fs.create_dir_all(&dir);
        let keep = format!("{dir}/.keep");
        if fs.read_file_path(&keep).is_err() {
            let _ = fs.create_file_path(&keep, b"");
        }
    }
    let files: [(&str, &[u8]); 3] = [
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
        if fs.read_file_path(path).is_err() {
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

/// Читает часы реального времени CMOS (QEMU: `-rtc base=localtime`).
fn read_rtc() -> WallClock {
    while cmos(0x0A) & 0x80 != 0 {
        core::hint::spin_loop();
    }
    let bcd = cmos(0x0B) & 0x04 == 0;
    let conv = |v: u8| if bcd { (v & 0x0F) + (v >> 4) * 10 } else { v };
    let minute = conv(cmos(0x02));
    let hour_raw = cmos(0x04);
    let pm = hour_raw & 0x80 != 0;
    let mut hour = conv(hour_raw & 0x7F);
    if cmos(0x0B) & 0x02 == 0 && pm {
        hour = (hour % 12) + 12;
    }
    let day = conv(cmos(0x07));
    let month = conv(cmos(0x08));
    let year = 2000 + conv(cmos(0x09)) as i32;
    // День недели по алгоритму Сакамото (0 = понедельник).
    let t = [0i32, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let dow = (y + y / 4 - y / 100 + y / 400 + t[(month.max(1) - 1) as usize % 12] + day as i32) % 7; // 0 = воскресенье
    WallClock { hour, minute, weekday: ((dow + 6) % 7) as u8, day, month }
}

// ------------------------------------------------------------------ время

static TSC_HZ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Монотонное время в секундах по откалиброванному TSC.
fn now_s() -> f64 {
    let hz = f64::from_bits(TSC_HZ.load(core::sync::atomic::Ordering::Relaxed));
    if hz > 0.0 { rdtsc() as f64 / hz } else { 0.0 }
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

/// Адаптер драйвера virtio-gpu к трейту рендерера.
struct VirglDevice {
    gpu: VirtioGpu,
    ctx: u32,
    frames_since_sync: u8,
    backing_upload_pending: bool,
    upload_drains: u64,
    throttle_drains: u64,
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
        self.gpu.submit_3d(self.ctx, cmds).map_err(err)
    }
    fn set_scanout(&mut self, res: u32, w: u32, h: u32) -> Result<(), String> {
        self.gpu.set_scanout(0, res, w, h).map_err(err)
    }
    fn present(&mut self, res: u32, w: u32, h: u32) -> Result<(), String> {
        self.gpu.flush(res, w, h).map_err(err)
    }
    fn wait(&mut self) -> Result<(), String> {
        self.gpu.wait().map_err(err)?;
        self.frames_since_sync = 0;
        self.backing_upload_pending = false;
        Ok(())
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
    let (w, h) = gpu.display_info().ok().and_then(|v| v.first().copied())
        .and_then(|(w, h)| fit_scanout(w, h)).unwrap_or((1280, 800));
    println!("Orbita OS: virgl display {}x{}", w, h);
    if let Err(e) = gpu.ctx_create(1, "orbita-ui") {
        println!("Orbita OS: virgl ctx_create failed: {e:?}");
        core::mem::forget(gpu);
        return None;
    }
    println!("Orbita OS: virgl context ready");
    Some((VirglDevice { gpu, ctx: 1, frames_since_sync: 0, backing_upload_pending: false, upload_drains: 0, throttle_drains: 0 }, w, h))
}

// ------------------------------------------------------------------ клавиатура

/// Декодер PS/2 set 1 → события `orbita-ui` (модификаторы, раскладка RU/EN).
#[derive(Clone, Copy)]
struct KeyDecoder {
    ext: bool,
    mods: Modifiers,
    russian: bool,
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
        KeyDecoder { ext: false, mods: Modifiers::default(), russian: false }
    }

    /// Обрабатывает байт: добавляет события и набранный текст.
    fn feed(&mut self, sc: u8, keys: &mut Vec<KeyEvent>, text: &mut String) {
        if sc == 0xE0 {
            self.ext = true;
            return;
        }
        let down = sc & 0x80 == 0;
        let code = sc & 0x7F;
        let ext = core::mem::replace(&mut self.ext, false);
        match (ext, code) {
            (_, 0x2A) | (_, 0x36) => {
                self.mods.shift = down;
                return;
            }
            (_, 0x1D) => {
                self.mods.ctrl = down;
                return;
            }
            (_, 0x38) => {
                // Alt+Shift — переключение раскладки.
                if down && self.mods.shift {
                    self.russian = !self.russian;
                }
                self.mods.alt = down;
                return;
            }
            _ => {}
        }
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
                _ => crate::console::map_scancode_set1(code, false).filter(|c| c.is_ascii_alphanumeric()).map(Key::Char),
            }
        };
        if let Some(k) = key {
            keys.push(KeyEvent { key: k, down, mods: self.mods });
        }
        if !down || self.mods.ctrl || self.mods.alt || ext {
            return;
        }
        if code == 0x39 {
            text.push(' ');
            return;
        }
        if self.russian {
            if let Some((_, c)) = RU_LOWER.iter().find(|(s, _)| *s == code) {
                let c = if self.mods.shift { c.to_uppercase().next().unwrap_or(*c) } else { *c };
                text.push(c);
                return;
            }
        }
        if let Some(c) = crate::console::map_scancode_set1(code, self.mods.shift) {
            if !c.is_control() {
                text.push(c);
            }
        }
    }
}

// Буфер PS/2 мал. Считываем сканкоды и во время длинной отрисовки,
// а интерпретируем на следующем кадре, не меняя порядок ввода.
fn collect_scancodes(scancodes: &mut VecDeque<u8>) {
    const CAPACITY: usize = 256;
    for _ in 0..64 {
        if scancodes.len() == CAPACITY {
            break;
        }
        let Some(scancode) = poll_ps2_data() else { break };
        scancodes.push_back(scancode);
    }
}

fn keyboard_frame(decoder: &mut KeyDecoder, scancodes: &mut VecDeque<u8>, input: &mut FrameInput) {
    let mut command = false;
    while let Some(&scancode) = scancodes.front() {
        let old_decoder = *decoder;
        let keys = input.keys.len();
        let text = input.text.len();
        decoder.feed(scancode, &mut input.keys, &mut input.text);
        let typed = input.text.len() != text;
        let command_key = input.keys[keys..].iter().any(|key| key.down && !typed);
        // Виджеты обрабатывают команды и текст раздельно. Ctrl+S, Enter
        // и Backspace не должны обгонять уже набранные символы.
        if (command && (command_key || typed)) || (command_key && text != 0) {
            *decoder = old_decoder;
            input.keys.truncate(keys);
            input.text.truncate(text);
            break;
        }
        command |= command_key;
        scancodes.pop_front();
    }
    input.mods = decoder.mods;
    if !input.text.is_empty() {
        input.mods.ctrl = false;
    }
}

// ------------------------------------------------------------------ сеть

/// Один круг обслуживания сети (то же, что делал текстовый цикл).
fn service_network(k: &KernelRefs, dhcp_started: &mut bool, dhcp_logged: &mut bool) {
    let (net, nic) = unsafe { (&mut *k.net, &mut *k.nic) };
    let Some(nic) = nic.as_mut() else { return };
    if !*dhcp_started {
        *dhcp_started = net.dhcp_start();
    }
    nic.drain_rx_with(|frame| {
        let _ = net.receive(frame);
    });
    if net.dhcp_bound && !*dhcp_logged {
        *dhcp_logged = true;
        println!("Orbita OS: dhcp bound ok (gui)");
    }
    crate::tcp_echo_service(net);
    while let Some(frame) = net.take_tx_frame() {
        nic.send(&frame);
    }
}

// ------------------------------------------------------------------ цикл

/// Запускает графический рабочий стол. Не возвращается.
pub(crate) fn run(
    k: KernelRefs,
    pci: &PciInventory,
    framebuffer: &mut Framebuffer,
    quantum_hz: u64,
    cpus: u32,
    memory: String,
) -> ! {
    println!("Orbita OS: gui starting (orbita-ui design system)");
    splash_step(0.9, "Графика");
    let _ = quantum_hz;
    let tsc_hz = calibrate_tsc();
    TSC_HZ.store(tsc_hz.to_bits(), core::sync::atomic::Ordering::Relaxed);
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
    unsafe {
        seed_home(&mut *k.fs);
        let env = &mut *k.env;
        if env.cwd() == "/" {
            env.set_cwd("/home/user");
        }
    }
    let mut desktop = Desktop::new(Box::new(port));

    let mut tablet = pci
        .devices()
        .iter()
        .find(|d| d.virtio_device_type == Some(VirtioDeviceType::Input))
        .and_then(|d| VirtioTablet::init(d).ok());
    println!("Orbita OS: pointer = {}", if tablet.is_some() { "virtio-tablet" } else { "PS/2 keyboard fallback (Ctrl+Alt)" });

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
    splash_end();
    let (mut width, mut height) = if gpu.is_some() { virgl_size } else { None }
        .unwrap_or_else(|| (framebuffer.width() as u32, framebuffer.height() as u32));
    let mut soft = SoftRenderer::new(width, height);
    let mut back = if gpu.is_none() { vec![0u32; (width * height) as usize] } else { Vec::new() };

    let mut keys = KeyDecoder::new();
    let mut scancodes = VecDeque::with_capacity(256);
    let mut keyboard_pointer = KeyboardPointer::default();
    let mut fps = 0.0f32;
    let mut frames_in_window = 0u32;
    let mut window_start = now();
    let mut cpu_ms = 0.0f32;
    let mut gpu_ms = 0.0f32;
    let mut last_sync = now();
    let mut dhcp_started = false;
    let mut dhcp_logged = false;
    let mut logged_first = false;
    let mut console_line = Vec::new();
    let mut last_display_check = now();
    let mut display_request = ResizeRequest::default();

    loop {
        service_network(&k, &mut dhcp_started, &mut dhcp_logged);

        if let Some((dev, r)) = gpu.as_mut() {
            let time = now();
            if time - last_display_check >= 0.05 {
                last_display_check = time;
                if dev.gpu.display_changed() {
                    match dev.gpu.display_info() {
                        Ok(displays) => display_request.update(
                            displays.first().and_then(|&(w, h)| fit_scanout(w, h)),
                            time,
                        ),
                        Err(error) => println!("Orbita OS: display query failed: {error:?}"),
                    }
                }
            }
            if let Some((w, h)) = display_request.take_ready(time) {
                if (w, h) != r.size() {
                    match r.resize(dev, w, h) {
                        Ok(()) => {
                            println!("Orbita OS: display resize requested {}x{}", w, h);
                            (width, height) = r.size();
                        }
                        Err(e) => println!("Orbita OS: resize failed: {e}"),
                    }
                }
            }
        }
        let scale = ui_scale(width, height);
        let mut input = FrameInput { width, height, scale, time: now(), ..Default::default() };
        collect_scancodes(&mut scancodes);
        keyboard_frame(&mut keys, &mut scancodes, &mut input);
        if let Some(t) = tablet.as_mut() {
            let s = t.poll();
            // Указатель — в логических пикселях интерфейса.
            input.mouse = Some(Vec2::new(s.x * width as f32 / scale, s.y * height as f32 / scale));
            input.buttons = MouseButtons(s.buttons);
            input.wheel = Vec2::new(0.0, -(s.wheel as f32) * 48.0);
        } else {
            keyboard_pointer.apply(&mut input);
        }
        input.fps = fps;
        input.cpu_ms = cpu_ms;
        input.gpu_ms = gpu_ms;

        let t0 = now();
        desktop.frame(&input);
        let t1 = now();
        let updated = match gpu.as_mut() {
            Some((dev, r)) => {
                let frame: *const orbita_ui::gfx::Frame = desktop.ui.p.frame();
                // SAFETY: кадр не меняется до следующего Desktop::frame.
                let updated = match r.render(dev, unsafe { &*frame }, &mut desktop.ui.p.fonts.atlas) {
                    Ok(()) => true,
                    Err(e) => {
                        println!("Orbita OS: gpu frame error: {e}");
                        (width, height) = r.size();
                        false
                    }
                };
                if !logged_first && updated {
                    virgl_active.set(true);
                    logged_first = true;
                    println!("Orbita OS: gui first frame on GPU, instances={} captures={} baked={} wall={:.0}ms bake={:.0}ms submit={:.0}ms", r.stats.instances, r.stats.captures, r.stats.baked, r.stats.wall_ms, r.stats.bake_ms, r.stats.submit_ms);
                }
                updated
            }
            None => {
                let frame = desktop.ui.p.frame();
                let mut last_poll = t1;
                let dmg = soft.render_with_poll(frame, &desktop.ui.p.fonts.atlas, &mut back, width as usize, || {
                    let t = now();
                    if t - last_poll >= 0.004 {
                        collect_scancodes(&mut scancodes);
                        last_poll = t;
                    }
                });
                present_gop(framebuffer, &back, width, &dmg);
                if !logged_first {
                    logged_first = true;
                    println!("Orbita OS: gui first frame (software)");
                }
                !dmg.is_empty()
            }
        };
        if crate::vm::active() && logged_first {
            if updated {
                crate::vm::output(orbita_proto::vm::PRESENT, 1);
            }
            vm_console(&k, desktop.sys.as_mut(), &mut console_line);
        }
        let t2 = now();
        cpu_ms = ((t1 - t0) * 1000.0) as f32;
        gpu_ms = ((t2 - t1) * 1000.0) as f32;
        frames_in_window += u32::from(updated);
        if t2 - window_start >= 0.5 {
            fps = (frames_in_window as f64 / (t2 - window_start)) as f32;
            frames_in_window = 0;
            window_start = t2;
        }
        // Изменённые файлы — на диск раз в 5 секунд.
        if t2 - last_sync > 5.0 {
            last_sync = t2;
            println!(
                "Orbita OS: gui stats updates_per_s={:.0} ui_ms={:.2} guest_render_ms={:.2}",
                fps, cpu_ms, gpu_ms
            );
            if let Some((dev, r)) = gpu.as_mut() {
                let q = dev.gpu.take_queue_stats();
                let uploads = core::mem::take(&mut dev.upload_drains);
                let throttles = core::mem::take(&mut dev.throttle_drains);
                println!(
                    "Orbita OS: virgl queue guest_encode_ms={:.2} guest_submit_ms={:.2} guest_finish_ms={:.2} instances={} captures={} cmds={} kicks={} frame_drains={} upload_finish={} throttle_finish={} pressure_drains={} sync_drains={}",
                    r.stats.encode_ms, r.stats.queue_ms, r.stats.finish_ms, r.stats.instances, r.stats.captures,
                    q.queued, q.kicks, q.frame_drains, uploads, throttles, q.pressure_drains, q.sync_drains,
                );
            }
            unsafe {
                if let Some((diskfs, disk, _)) = (*k.disk).as_mut() {
                    let n = sync_ram_to_disk(diskfs, disk, &mut *k.fs);
                    if n > 0 {
                        println!("Orbita OS: vfs sync wrote {n} file(s) to disk");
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
    let info = fb.info;
    let stride_px = info.stride; // UEFI GOP: шаг строки в пикселях
    for r in damage {
        let x0 = r.x.max(0.0) as usize;
        let y0 = r.y.max(0.0) as usize;
        let x1 = (r.right() as usize).min(info.width);
        let y1 = (r.bottom() as usize).min(info.height);
        for y in y0..y1 {
            let src = &back[y * width as usize + x0..y * width as usize + x1];
            unsafe {
                let dst = (info.base as *mut u32).add(y * stride_px + x0);
                core::ptr::copy_nonoverlapping(src.as_ptr(), dst, x1 - x0);
            }
        }
    }
}

// ------------------------------------------------------------------ заставка

/// Загрузочная заставка в стиле дизайн-системы: тёмный `surface-base`,
/// ambient-свечение, логотип Orbita, название, этап загрузки и полоса
/// прогресса. Рисуется программно в UEFI GOP — до того, как поднимется
/// virtio-gpu; перерисовываются только изменившиеся области.
pub(crate) struct Splash {
    painter: orbita_ui::gfx::Painter,
    soft: SoftRenderer,
    back: Vec<u32>,
    base: *mut u8,
    stride_px: usize,
    w: u32,
    h: u32,
    progress: f32,
    stage: String,
}

unsafe impl Send for Splash {}

static SPLASH: spin::Mutex<Option<Splash>> = spin::Mutex::new(None);

impl Splash {
    fn draw(&mut self) {
        use orbita_ui::gfx::Paint;
        use orbita_ui::{Color, Rect, tokens};
        let t = tokens::DARK;
        let p = &mut self.painter;
        p.begin_frame(self.w, self.h, 1.0, t.surface_base);
        let s = p.screen;
        // Тот же фон, что в первом кадре анимации загрузки оболочки
        // (`shell::chrome::intro`), — переход GOP → GPU незаметен.
        p.rect(s, 0.0, Paint::blob(0.5, 1.05, 0.7, 0.84, t.amb_blue.percent(0.6), 0.75));
        p.rect(s, 0.0, Paint::blob(0.15, -0.05, 0.45, 0.54, t.amb_indigo.percent(0.4), 0.75));
        p.noise(s, 0.0, 0.05);
        let c = s.center();
        // Тот же логотип, что в первом кадре анимации загрузки.
        orbita_ui::shell::logo::draw(p, c, 128.0, &t, -0.45, 1.0);
        let _ = Rect::ZERO;
        let _ = (&self.stage, self.progress);
        let _ = Color::WHITE;
        p.end_frame();
        let dmg = self.soft.render(p.frame(), &p.fonts.atlas, &mut self.back, self.w as usize);
        for r in &dmg {
            let x0 = r.x.max(0.0) as usize;
            let x1 = (r.right() as usize).min(self.w as usize);
            for y in (r.y.max(0.0) as usize)..(r.bottom() as usize).min(self.h as usize) {
                let src = &self.back[y * self.w as usize + x0..y * self.w as usize + x1];
                unsafe {
                    let dst = (self.base as *mut u32).add(y * self.stride_px + x0);
                    core::ptr::copy_nonoverlapping(src.as_ptr(), dst, x1 - x0);
                }
            }
        }
    }
}

/// Показывает заставку на GOP framebuffer (вызывается в начале загрузки).
pub(crate) fn splash_begin(fb: &Framebuffer) {
    let info = fb.info;
    let (w, h) = (info.width as u32, info.height as u32);
    let mut s = Splash {
        painter: orbita_ui::gfx::Painter::new(),
        soft: SoftRenderer::new(w, h),
        back: vec![0u32; (w * h) as usize],
        base: info.base,
        stride_px: info.stride, // UEFI GOP: шаг строки в пикселях
        w,
        h,
        progress: 0.02,
        stage: String::from("Запуск ядра"),
    };
    s.draw();
    *SPLASH.lock() = Some(s);
}

/// Обновляет этап и прогресс заставки (`0.0..=1.0`).
pub(crate) fn splash_step(progress: f32, stage: &str) {
    if let Some(s) = SPLASH.lock().as_mut() {
        s.progress = progress.clamp(0.0, 1.0);
        s.stage = String::from(stage);
        s.draw();
    }
}

/// Убирает заставку и освобождает её память.
pub(crate) fn splash_end() {
    *SPLASH.lock() = None;
}


/// Poll the VM console after desktop initialization. Commands use the desktop's shell
/// and filesystem. EOF arrives as a graceful shutdown request from the machine.
fn vm_console(k: &KernelRefs, sys: &mut dyn SystemPort, line: &mut Vec<u8>) {
    use orbita_proto::vm::{CONSOLE, EXIT};
    static READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if !READY.swap(true, core::sync::atomic::Ordering::Relaxed) {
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
    loop {
        let byte = crate::vm::input(CONSOLE);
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
                    sync_ram_to_disk(fs, disk, unsafe { &mut *k.fs });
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
