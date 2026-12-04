//! Рабочий стол Orbita (дизайн-система `orbita-ui`) в ядре.
//!
//! Главный цикл графического режима:
//!
//! ```mermaid
//! flowchart TD
//!     N[сеть: DHCP, e1000, TCP-эхо] --> I
//!     I[ввод: PS/2 клавиатура + virtio-tablet] --> F[Desktop::frame]
//!     F --> R{virtio-gpu с virgl?}
//!     R -->|да| G[GpuRenderer: TGSI-шейдеры на видеокарте хоста]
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
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;

use orbita_fs::{MemoryVolume, VolumeInspector};
use orbita_hw::virtio_gpu::{Resource3d, VirtioGpu};
use orbita_hw::virtio_input::VirtioTablet;
use orbita_hw::{PciInventory, VirtioDeviceType, poll_ps2_data};
use orbita_net::NetworkStack;
use orbita_process::ProcessEngine;
use orbita_shell::{ShellEnvironment, ShellOutput, ShellRuntime};
use orbita_std::println;
use orbita_ui::gfx::soft::SoftRenderer;
use orbita_ui::input::{FrameDemand, FrameInput, Key, KeyEvent, Modifiers, MouseButtons};
use orbita_ui::system::{DirEntry, ExecOutput, SysInfo, SystemPort, WallClock, WiredNetwork};
use orbita_ui::{Desktop, Vec2};
use orbita_video::Framebuffer;
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc};

use crate::disk::{AhciSectorDisk, is_persistent_path, sync_ram_to_disk};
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
    pub disk: *mut Option<(OrbitaDiskFs, AhciSectorDisk, String)>,
}

/// [`SystemPort`] ядра: shell, файлы, сеть, часы RTC.
struct KernelPort {
    k: KernelRefs,
    runtime: ShellRuntime,
    info: SysInfo,
    clock: Cell<(f64, Option<WallClock>)>,
}

impl KernelPort {
    fn new(k: KernelRefs, info: SysInfo) -> Self {
        Self { k, runtime: ShellRuntime::new(), info, clock: Cell::new((f64::NEG_INFINITY, None)) }
    }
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
        self.info.clone()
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
        let ram = unsafe { &mut *self.k.fs };
        let path = format!("/{}", path.split('/').map(str::trim)
            .filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/"));
        if is_persistent_path(&path) {
            if let Some((fs, disk, _)) = unsafe { (*self.k.disk).as_mut() } {
                disk.sync_user_namespace(fs, ram).map_err(|e| format!("Диск: {e:?}"))?;
                let previous = ram.read_file_path(&path).ok();
                ram.create_file_path(&path, data).map_err(|e| format!("{e:?}"))?;
                if !fs.write_file(disk, &path, data) {
                    // The editor keeps its buffer on failure. Restore the
                    // previous RAM entry so the next save can retry safely.
                    if let Some(bytes) = previous {
                        let _ = ram.create_file_path(&path, &bytes);
                    } else {
                        let _ = ram.remove_path(&path);
                    }
                    return Err(String::from("Не удалось записать на диск"));
                }
                return Ok(());
            }
        }
        ram.create_file_path(&path, data).map_err(|e| format!("{e:?}"))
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
        let (last_sample, clock) = self.clock.get();
        let now = now_s();
        if now - last_sample < 1.0 {
            return clock;
        }
        let clock = read_rtc().or(clock);
        self.clock.set((now, clock));
        clock
    }

    fn network(&self) -> String {
        self.wired_network().map_or_else(
            || String::from("Проводной адаптер отсутствует"),
            |net| format!("{} · {}", net.name, net.status()),
        )
    }

    fn wired_link(&self) -> Option<bool> {
        unsafe { (*self.k.nic).as_ref() }.map(|nic| nic.link_up())
    }

    fn wired_network(&self) -> Option<WiredNetwork> {
        let net = unsafe { &*self.k.net };
        let iface = net
            .interfaces
            .iter()
            .find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)?;
        let link_up = self.wired_link().unwrap_or(iface.up);
        Some(WiredNetwork {
            name: iface.name.clone(),
            link_up,
            address: (iface.address.0 != [0; 4]).then(|| format!("{}/{}", iface.address.text(), iface.prefix)),
            gateway: iface.gateway.map(|gateway| gateway.text()),
            dhcp_bound: net.dhcp_bound,
        })
    }
}

/// Создаёт домашнюю папку пользователя, если её ещё нет.
///
/// `/home` синхронизируется на диск OrbitaFS (см. `disk::SYNCED_TREES`).
/// Существующие файлы не перезаписываются.
fn seed_home(fs: &mut MemoryVolume) {
    const INITIALIZED: &str = "/var/lib/orbita/.desktop-initialized";
    if fs.read_file_path(INITIALIZED).is_ok() {
        return;
    }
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
for i in 1 2 3
do
  echo \"step $i\"
done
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
    if fs.create_dir_all("/var/lib/orbita").is_ok() {
        let _ = fs.create_file_path(INITIALIZED, b"");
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

/// Читает часы CMOS. При обновлении RTC следующий кадр сможет использовать
/// предыдущие показания без ожидания устройства.
fn read_rtc() -> Option<WallClock> {
    let sample = || {
        if cmos(0x0a) & 0x80 != 0 {
            return None;
        }
        let registers = [0x0b, 0x00, 0x02, 0x04, 0x07, 0x08, 0x09].map(cmos);
        (cmos(0x0a) & 0x80 == 0).then_some(registers)
    };
    let registers = sample()?;
    if sample()? != registers {
        return None;
    }
    let [status, _, minute, hour, day, month, year] = registers;
    WallClock::from_cmos(status, minute, hour, day, month, year)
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
    fn finish(&mut self) -> Result<(), String> {
        // GPU-команды идут последовательно в одной virtqueue, поэтому кадрам
        // не нужно ждать CPU round-trip каждый раз. Upload читает память гостя
        // напрямую — после него обязательно ждём до следующей мутации backing.
        // Для обычных кадров ограничиваем очередь тремя кадрами.
        self.frames_since_sync = self.frames_since_sync.saturating_add(1);
        if self.backing_upload_pending || self.frames_since_sync >= 3 {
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
fn init_virgl(pci: &PciInventory) -> Option<(VirglDevice, u32, u32, String)> {
    let dev = pci.devices().iter().find(|d| d.virtio_device_type == Some(VirtioDeviceType::Gpu))?;
    let mut gpu = match VirtioGpu::init(dev) {
        Ok(g) => g,
        Err(e) => {
            println!("Orbita OS: virtio-gpu init failed: {e:?}");
            return None;
        }
    };
    println!("Orbita OS: {}", gpu.describe());
    if !gpu.virgl {
        println!("Orbita OS: virtio-gpu без virgl (нужен -device virtio-vga-gl -display sdl,gl=on)");
        return None;
    }
    let mut capsets = Vec::new();
    for i in 0..4 {
        if let Ok(c) = gpu.capset_info(i) {
            capsets.push(c);
        }
    }
    println!("Orbita OS: virgl capsets {:?}", capsets);
    let (w, h) = gpu.display_info().ok().and_then(|v| v.first().copied()).unwrap_or((1280, 800));
    println!("Orbita OS: virgl display {}x{}", w, h);
    if let Err(e) = gpu.ctx_create(1, "orbita-ui") {
        println!("Orbita OS: virgl ctx_create failed: {e:?}");
        return None;
    }
    println!("Orbita OS: virgl context ready");
    let api = String::from("virgl · OpenGL хоста");
    Some((VirglDevice { gpu, ctx: 1, frames_since_sync: 0, backing_upload_pending: false }, w, h, api))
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
    for frame in nic.poll_rx() {
        let _ = net.receive(&frame);
    }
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
    cpus: u32,
    memory: String,
    hostname: String,
) -> ! {
    println!("Orbita OS: gui starting (orbita-ui design system)");
    splash_step(0.9, "Графика");
    let tsc_hz = calibrate_tsc();
    TSC_HZ.store(tsc_hz.to_bits(), core::sync::atomic::Ordering::Relaxed);
    println!("Orbita OS: tsc {} MHz", (tsc_hz / 1.0e6) as u64);
    let now = || rdtsc() as f64 / tsc_hz;

    let virgl = init_virgl(pci);
    let (width, height, gpu_name, renderer_name) = match &virgl {
        Some((_, w, h, api)) => (*w, *h, String::from("virtio-gpu (видеокарта хоста)"), format!("GPU · {api}")),
        None => (framebuffer.width() as u32, framebuffer.height() as u32, String::from("UEFI GOP"), String::from("программный (CPU)")),
    };

    let mut info = SysInfo {
        os: format!("Orbita OS {}", env!("CARGO_PKG_VERSION")),
        machine: String::from("x86_64 / UEFI"),
        cpus,
        memory,
        gpu: String::from("UEFI GOP"),
        renderer: String::from("Программный растр"),
        hostname,
    };
    let port = KernelPort::new(k, info.clone());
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
    println!("Orbita OS: pointer = {}", if tablet.is_some() { "virtio-tablet" } else { "нет (только клавиатура)" });

    let mut gpu = match virgl {
        Some((mut dev, w, h, _)) => match GpuRenderer::new(&mut dev, w, h, &desktop.ui.p.fonts.atlas) {
            Ok(mut r) => {
                r.clock = Some(now_s);
                println!("Orbita OS: gui renderer = virgl GPU {}x{}", w, h);
                Some((dev, r))
            }
            Err(e) => {
                println!("Orbita OS: virgl renderer init failed: {e} — программный режим");
                None
            }
        },
        None => None,
    };
    desktop.software = gpu.is_none();
    if gpu.is_some() {
        info.gpu = gpu_name;
        info.renderer = renderer_name;
        desktop.sys = Box::new(KernelPort::new(k, info));
    }
    splash_end();
    let (mut width, mut height) = if gpu.is_some() { (width, height) } else { (framebuffer.width() as u32, framebuffer.height() as u32) };
    let mut soft = SoftRenderer::with_half_res_wallpaper(width, height);
    let mut back = if gpu.is_none() { vec![0u32; (width * height) as usize] } else { Vec::new() };

    let mut keys = KeyDecoder::new();
    let mut scancodes = VecDeque::with_capacity(256);
    let mut mouse = Vec2::new(width as f32 * 0.5 / ui_scale(width, height), height as f32 * 0.5 / ui_scale(width, height));
    let mut buttons = 0u8;
    let mut fps = 0.0f32;
    let render_start = now();
    let mut last_update = f64::NEG_INFINITY;
    let mut last_scene = f64::NEG_INFINITY;
    let mut demand = FrameDemand::Animate;
    let update_interval = if gpu.is_some() { 1.0 / 160.0 } else { 1.0 / 60.0 };
    let mut frames_in_window = 0u32;
    let mut window_start = now();
    let mut cpu_ms = 0.0f32;
    let mut gpu_ms = 0.0f32;
    let mut cpu_sum = 0.0;
    let mut present_sum = 0.0;
    let mut last_sync = now();
    let (mut layouts, mut presents) = (0u32, 0u32);
    let mut dhcp_started = false;
    let mut dhcp_logged = false;
    let mut logged_first = false;
    let mut last_display_check = now();

    loop {
        service_network(&k, &mut dhcp_started, &mut dhcp_logged);
        let frame_time = now();
        if frame_time - last_update < update_interval {
            core::hint::spin_loop();
            continue;
        }
        last_update = frame_time;

        // Окно QEMU сменило размер — подстраиваем разрешение (любой экран).
        if now() - last_display_check > 0.25 {
            last_display_check = now();
            if let Some((dev, r)) = gpu.as_mut() {
                if dev.gpu.display_changed() {
                    if let Some((w, h)) = dev.gpu.display_info().ok()
                        .and_then(|v| v.first().copied())
                        .filter(|&(w, h)| w > 0 && h > 0)
                    {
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
        let mut input = FrameInput { width, height, scale, time: frame_time, ..Default::default() };
        collect_scancodes(&mut scancodes);
        keyboard_frame(&mut keys, &mut scancodes, &mut input);
        if let Some(t) = tablet.as_mut() {
            let s = t.poll();
            // Указатель — в логических пикселях интерфейса.
            mouse = Vec2::new(s.x * width as f32 / scale, s.y * height as f32 / scale);
            buttons = s.buttons;
            input.wheel = Vec2::new(0.0, -(s.wheel as f32) * 48.0);
        }
        input.mouse = Some(mouse);
        input.buttons = MouseButtons(buttons);
        input.fps = fps;
        input.cpu_ms = cpu_ms;
        input.gpu_ms = gpu_ms;

        // Интерфейс остаётся обновляемым для RTC, сети и проводника.
        // Опрос клавиатуры и мыши идёт и между периодическими кадрами.
        const DATA_INTERVAL: f64 = 0.25;
        if frame_time - last_scene < DATA_INTERVAL
            && !demand.due(frame_time)
            && !input.needs_frame_from(&desktop.ui.input)
        {
            continue;
        }
        last_scene = frame_time;
        layouts += 1;
        let t0 = now();
        desktop.frame(&input);
        demand = desktop.frame_demand();
        let t1 = now();
        let presented = match gpu.as_mut() {
            Some((dev, r)) => {
                let frame: *const orbita_ui::gfx::Frame = desktop.ui.p.frame();
                // SAFETY: кадр не меняется до следующего Desktop::frame.
                match r.render(dev, unsafe { &*frame }, &mut desktop.ui.p.fonts.atlas) {
                    Err(e) => {
                        println!("Orbita OS: gpu frame error: {e}");
                        false
                    }
                    Ok(()) => {
                        if !logged_first {
                            logged_first = true;
                            println!("Orbita OS: gui first frame on GPU, instances={} captures={} baked={} wall={:.0}ms bake={:.0}ms submit={:.0}ms", r.stats.instances, r.stats.captures, r.stats.baked, r.stats.wall_ms, r.stats.bake_ms, r.stats.submit_ms);
                        }
                        true
                    }
                }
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
                if !logged_first && !dmg.is_empty() {
                    logged_first = true;
                    println!("Orbita OS: gui first frame (software), preparation={:.2}ms raster_and_present={:.2}ms since_init={:.2}ms",
                        (t1 - t0) * 1000.0, (now() - t1) * 1000.0, (now() - render_start) * 1000.0);
                }
                !dmg.is_empty()
            }
        };
        let t2 = now();
        if presented {
            presents += 1;
            frames_in_window += 1;
            cpu_sum += (t1 - t0) * 1000.0;
            present_sum += (t2 - t1) * 1000.0;
        }
        if t2 - window_start >= 0.5 {
            fps = (frames_in_window as f64 / (t2 - window_start)) as f32;
            if frames_in_window > 0 {
                cpu_ms = (cpu_sum / frames_in_window as f64) as f32;
                gpu_ms = (present_sum / frames_in_window as f64) as f32;
            }
            frames_in_window = 0;
            cpu_sum = 0.0;
            present_sum = 0.0;
            window_start = t2;
        }
        // Изменённые файлы — на диск раз в 5 секунд.
        if t2 - last_sync > 5.0 {
            last_sync = t2;
            let (inst, caps) = gpu.as_ref().map(|(_, r)| (r.stats.instances, r.stats.captures)).unwrap_or((0, 0));
            println!(
                "Orbita OS: gui stats fps={:.0} prepare={:.2}ms present={:.2}ms instances={} captures={} layouts={} presents={}",
                fps, cpu_ms, gpu_ms, inst, caps, layouts, presents
            );
            layouts = 0;
            presents = 0;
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
                copy_bgra_row(src, dst, info.format);
            }
        }
    }
}

// Внутренний растр BGRA преобразуется в порядок байтов GOP.
unsafe fn copy_bgra_row(src: &[u32], dst: *mut u32, format: orbita_video::PixelFormat) {
    use orbita_video::PixelFormat;
    if matches!(format, PixelFormat::Abgr | PixelFormat::Bgr) {
        // В GOP BGR старший байт зарезервирован и не влияет на цвет.
        unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
    } else {
        for (i, &bgra) in src.iter().enumerate() {
            let color = orbita_video::Color::rgb((bgra >> 16) as u8, (bgra >> 8) as u8, bgra as u8);
            unsafe { dst.add(i).write(format.pack(color)) };
        }
    }
}

// ------------------------------------------------------------------ заставка

/// Маленькая область заставки поверх однотонной заливки GOP.
struct Splash {
    painter: orbita_ui::gfx::Painter,
    soft: SoftRenderer,
    back: Vec<u32>,
    fb: orbita_video::FramebufferInfo,
    w: u32,
    h: u32,
}

unsafe impl Send for Splash {}

static SPLASH: spin::Mutex<Option<Splash>> = spin::Mutex::new(None);

impl Splash {
    fn draw(&mut self, progress: f32, stage: &str) {
        use orbita_ui::{Rect, tokens};
        use orbita_ui::gfx::Paint;
        let t = tokens::DARK;
        let p = &mut self.painter;
        p.begin_frame(self.w, self.h, 1.0, t.surface_base);
        let s = p.screen;
        let logo = (s.w * 0.42).min(s.h * 0.46);
        orbita_ui::shell::logo::draw(p, Vec2::new(s.w * 0.5, s.h * 0.34), logo, &t, -0.45, 1.0);
        let label = Rect::new(8.0, s.h * 0.63, s.w - 16.0, 28.0);
        p.text_in(label, &tokens::text::BODY_MD, stage, t.ink_muted, 0.5);
        let track = Rect::new(s.w * 0.15, s.h * 0.84, s.w * 0.70, 4.0);
        p.rect(track, 2.0, Paint::Solid(t.stroke_subtle));
        p.rect(Rect::new(track.x, track.y, track.w * progress.clamp(0.0, 1.0), track.h), 2.0, Paint::Solid(t.accent));
        p.end_frame();

        let damage = self.soft.render(p.frame(), &p.fonts.atlas, &mut self.back, self.w as usize);
        let ox = (self.fb.width - self.w as usize) / 2;
        let oy = (self.fb.height - self.h as usize) / 2;
        for r in damage {
            let x0 = r.x as usize;
            let x1 = r.right() as usize;
            for y in r.y as usize..r.bottom() as usize {
                let offset = y * self.w as usize;
                let row = &self.back[offset + x0..offset + x1];
                unsafe {
                    let dst = (self.fb.base as *mut u32).add((oy + y) * self.fb.stride + ox + x0);
                    copy_bgra_row(row, dst, self.fb.format);
                }
            }
        }
    }
}

/// Показывает заставку на GOP framebuffer (вызывается в начале загрузки).
pub(crate) fn splash_begin(fb: &mut Framebuffer) {
    let bg = orbita_ui::tokens::DARK.surface_base.to_bgra_u32();
    fb.fill(orbita_video::Color::rgb((bg >> 16) as u8, (bg >> 8) as u8, bg as u8));
    let info = fb.info;
    let (w, h) = (info.width.min(300) as u32, info.height.min(200) as u32);
    let mut splash = Splash {
        painter: orbita_ui::gfx::Painter::new(),
        soft: SoftRenderer::new(w, h),
        back: vec![0u32; (w * h) as usize],
        fb: info,
        w,
        h,
    };
    splash.draw(0.02, "Запуск ядра");
    *SPLASH.lock() = Some(splash);
}

/// Обновляет этап и прогресс заставки.
pub(crate) fn splash_step(progress: f32, stage: &str) {
    if let Some(s) = SPLASH.lock().as_mut() {
        s.draw(progress, stage);
    }
}

/// Убирает заставку и освобождает её память.
pub(crate) fn splash_end() {
    *SPLASH.lock() = None;
}
