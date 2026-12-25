//! Userspace Orbita machine. KVM, WHP or Unicorn supplies the CPU. Guest
//! devices, address space, disk access and display submissions live here.
use crate::scanout::Scanout;
mod draw;
mod entropy;
mod image;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod kvm;
mod net;
#[cfg(feature = "software")]
mod software;
#[cfg(any(test, all(target_os = "windows", target_arch = "x86_64")))]
mod whp;
#[cfg(feature = "window")]
mod window;
use image::Image;
use orbita_proto::vm::*;
use orbita_vm::disk::DiskImage;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::{Duration, Instant};
#[cfg(feature = "software")]
use unicorn_engine::{
    RegisterX86, Unicorn,
    unicorn_const::{Arch, Mode, Prot},
};

type Error = Box<dyn std::error::Error>;
const CAPACITY: u64 = 5 * 1024 * 1024 * 1024;
const PCI_VENDOR: u32 = 0xfffe; // Machine-local IDs, never forwarded to host config space.

#[cfg(any(
    test,
    all(
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    )
))]
const PML4: u64 = 0x100000;
#[cfg(any(
    test,
    all(
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    )
))]
const GDT: u64 = 0x110000;
#[cfg(any(
    test,
    all(
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    )
))]
const GDT_LIMIT: u16 = 23;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Accel {
    #[default]
    Auto,
    Software,
    Kvm,
    Whp,
}

impl Accel {
    fn software(reason: &str) -> Result<Self, Error> {
        if cfg!(feature = "software") {
            eprintln!("Orbita VM: {reason}. Using software x86-64.");
            Ok(Self::Software)
        } else {
            let host = if cfg!(windows) {
                "Enable Windows Hypervisor Platform (HypervisorPlatform) and CPU virtualization"
            } else {
                "Allow access to /dev/kvm on Linux x86-64"
            };
            Err(format!("{reason}. {host}, or run dmx runvm-soft / vm-soft / vm-phone-soft (--features software).").into())
        }
    }
    fn resolve(self) -> Result<Self, Error> {
        if self == Self::Software {
            return Self::software("requested by --accel=software");
        }
        let result: Result<Self, Error> = match self {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Self::Auto | Self::Kvm => kvm::available().map(|()| Self::Kvm),
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            Self::Auto | Self::Whp => whp::available().map(|()| Self::Whp),
            _ => Err(format!("no {self:?} accelerator on this platform").into()),
        };
        match result {
            Err(e) if self == Self::Auto => Self::software(&e.to_string()),
            other => other,
        }
    }
}

struct Devices {
    accel: Accel,
    display: u32,
    #[cfg(feature = "window")]
    port: Option<window::Port>,
    #[cfg(feature = "window")]
    offered: Option<DesktopMode>,
    #[cfg(feature = "window")]
    resized: bool,
    closing: Option<Instant>,
    gpu: Scanout,
    compositor: Option<crate::scanout::desktop::Renderer>,
    composed: bool,
    seen_composition: bool,
    disk: DiskImage,
    net: net::Adapter,
    input: Receiver<u8>,
    config: u32,
    cmos: u8,
    uart_lcr: u8,
    pit_start: Instant,
    boot_start: Instant,
    status: bool,
    frame_path: Option<PathBuf>,
    frames: u64,
    exited: bool,
}

fn save_ppm(path: &Path, (w, h): (u32, u32), pixels: &[u8]) -> Result<(), Error> {
    let mut file = io::BufWriter::new(std::fs::File::create_new(path)?);
    write!(file, "P6\n{w} {h}\n255\n")?;
    for px in pixels.chunks_exact(4) {
        file.write_all(&[px[2], px[1], px[0]])?;
    }
    file.flush()?;
    Ok(())
}

fn pci_read(address: u32, network: bool) -> u32 {
    if address & 0x8000_0000 == 0 {
        return u32::MAX;
    }
    let slot = (address & 0x00ff_ff00) >> 8;
    let (device, class) = match slot {
        0 => (1, 0x060000),             // host bridge
        8 => (2, 0x038000),             // paravirtual display
        16 => (3, 0x018000),            // paravirtual block
        24 if network => (4, 0x020000), // paravirtual Ethernet
        _ => return u32::MAX,
    };
    match address & 0xfc {
        0 => (device << 16) | PCI_VENDOR,
        8 => class << 8,
        _ => 0,
    }
}

impl Devices {
    fn adapter_name(&self) -> [u8; 256] {
        let mut name = [0; 256];
        let label = &self.gpu.adapter;
        let mut end = label.len().min(255);
        while !label.is_char_boundary(end) {
            end -= 1;
        }
        name[..end].copy_from_slice(&label.as_bytes()[..end]);
        name
    }

    fn event(&mut self) -> u32 {
        #[cfg(feature = "window")]
        if let Some(sample) = self.port.as_mut().and_then(window::Port::poll) {
            if sample == Sample::Close {
                self.closing.get_or_insert_with(Instant::now);
            }
            if let Sample::Resize(mode) = sample {
                if self.display != DESKTOP || mode.size() == self.gpu.size() {
                    return 0;
                }
                self.offered = Some(mode);
            }
            return sample.encode();
        }
        0
    }

    fn published(&mut self) {
        let (w, h) = self.gpu.size();
        self.frames += 1;
        #[cfg(feature = "window")]
        if let Some(port) = &self.port {
            if std::mem::take(&mut self.resized) {
                port.replace(self.gpu.surface_texture());
                eprintln!("Orbita VM: guest frame {w}x{h} after resize");
            }
            port.presented();
        }
        if self.frames == 1 {
            eprintln!(
                "Orbita VM: first frame {w}x{h} in {} ms",
                self.boot_start.elapsed().as_millis()
            );
        }
    }

    fn check_timeout(&self) -> Result<(), Error> {
        if self.frames == 0 && self.boot_start.elapsed() > Duration::from_secs(180) {
            return Err("guest timed out before its first frame".into());
        }
        if self
            .closing
            .is_some_and(|t| t.elapsed() > Duration::from_secs(20))
        {
            return Err("guest did not acknowledge shutdown".into());
        }
        Ok(())
    }

    fn input(&mut self, port: u16, size: usize) -> u32 {
        let d = self;
        match port {
            PROCESSOR if size == 4 => match d.accel {
                Accel::Kvm => CPU_KVM,
                Accel::Whp => CPU_WHP,
                _ => 0,
            },
            NET_STATUS | NET_TX | NET_RX if size == 4 => d.net.read(port),
            BOOT_ENTROPY if size == 4 => SEED_SIZE as u32,
            composite::VERSION_PORT if size == 4 && d.compositor.is_some() => composite::VERSION,
            composite::SUBMIT_PORT if size == 4 => u32::from(d.composed),
            DISPLAY if size == 4 => d.display,
            RESIZE_COMMIT if size == 4 && d.display == DESKTOP => {
                let (w, h) = d.gpu.size();
                DesktopMode::new(w as u32, h as u32).map_or(0, DesktopMode::encode)
            }
            EVENT if size == 4 => d.event(),
            CONSOLE if size == 4 && d.closing.is_some() => 256,
            CONSOLE if size == 4 && d.display != 0 => u32::MAX,
            0xcfc..=0xcff => pci_read(d.config, d.net.is_present()) >> ((port - 0xcfc) * 8),
            0x3fd => 0x60, // UART transmitter idle
            0x61 => {
                if d.pit_start.elapsed() >= Duration::from_millis(50) {
                    0x21
                } else {
                    1
                }
            }
            0x71 => {
                let now = time::OffsetDateTime::now_utc();
                match d.cmos {
                    0 => now.second().into(),
                    2 => now.minute().into(),
                    4 => now.hour().into(),
                    7 => now.day().into(),
                    8 => now.month() as u32,
                    9 => (now.year() % 100) as u32,
                    0x0b => 6,
                    _ => 0,
                }
            }
            SECTORS if size == 4 => (d.disk.capacity() / 512) as u32,
            STATUS if size == 4 => u32::from(d.status),
            CONSOLE if size == 4 => match d.input.try_recv() {
                Ok(byte) => byte.into(),
                Err(TryRecvError::Empty) => u32::MAX,
                Err(TryRecvError::Disconnected) => {
                    d.closing = Some(Instant::now());
                    256
                }
            },
            _ => 0,
        }
    }

    fn output(&mut self, port: u16, size: usize, value: u32, low: &mut [u8]) -> Result<(), Error> {
        match port {
            IDLE if size == 4 => std::thread::park_timeout(Duration::from_micros(700)),
            0xcf8 if size == 4 => self.config = value,
            0x3fb => self.uart_lcr = value as u8,
            0x3f8 if self.uart_lcr & 0x80 == 0 => {
                let mut out = io::stdout().lock();
                out.write_all(&[value as u8])?;
                if value as u8 == b' ' || value as u8 == b'\n' {
                    out.flush()?;
                }
            }
            0x70 => self.cmos = (value & 0x7f) as u8,
            0x61 if value & 1 != 0 => self.pit_start = Instant::now(),
            NET_TX | NET_RX if size == 4 => self.net.write(port, value, low),
            READ | WRITE if size == 4 => {
                let offset = u64::from(value) * 512;
                self.status = false;
                if offset < self.disk.capacity() {
                    let sector = &mut low[BOUNCE as usize..BOUNCE as usize + 512];
                    if port == READ {
                        self.disk.read_at(offset, sector)?;
                    } else {
                        self.disk.write_at(offset, sector)?;
                    }
                    self.status = true;
                }
            }
            #[cfg(feature = "window")]
            RESIZE_COMMIT if size == 4 && self.display == DESKTOP => {
                if let Some(mode) = self.offered.take()
                    && mode.encode() == value
                {
                    self.gpu.resize(mode);
                    self.resized = true;
                }
            }
            composite::SUBMIT_PORT if size == 4 => {
                let packet = if value == composite::VERSION {
                    low.get(composite::LIST..composite::LIST + composite::LIST_BYTES)
                        .and_then(|list| draw::Packet::decode(list, self.display_size()))
                } else {
                    None
                };
                self.compose(packet, low)?;
            }
            PRESENT | TRIANGLE if size == 4 && value == 1 => {
                let (w, h) = self.gpu.size();
                let pixels = &low[FRAME as usize..FRAME as usize + w * h * 4];
                let triangle = (port == TRIANGLE).then(|| {
                    low[VERTICES as usize..VERTICES as usize + 36]
                        .try_into()
                        .unwrap()
                });
                let rendered = self.gpu.draw(
                    pixels,
                    triangle,
                    self.frame_path.is_some() || triangle.is_some(),
                )?;
                if let Some(image) = rendered {
                    if port == TRIANGLE {
                        let result = result_frame(w, h) as usize;
                        low[result..result + image.len()].copy_from_slice(&image);
                    } else if let Some(path) = self.frame_path.take() {
                        save_ppm(&path, (w as u32, h as u32), &image)?;
                    }
                }
                if port == PRESENT {
                    self.published();
                }
            }
            EXIT if size == 4 && value == 0 => {
                self.disk.sync_all()?;
                self.exited = true;
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Options {
    window: bool,
    phone: bool,
    accel: Option<Accel>,
    frame: Option<PathBuf>,
    require_gpu: bool,
    cpu_ui: bool,
    network: bool,
    host_loopback: bool,
    terminal: bool,
}
impl Options {
    pub(super) fn parse(args: &[OsString]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(option) = args.next() {
            match option.to_str().ok_or("boot option must be text")? {
                "--frame" if options.frame.is_none() => {
                    options.frame = Some(args.next().ok_or("--frame needs a new PPM path")?.into())
                }
                "--require-gpu" if !options.require_gpu => options.require_gpu = true,
                "--terminal" if !options.terminal => options.terminal = true,
                "--network" if !options.network => options.network = true,
                "--host-loopback" if !options.host_loopback => options.host_loopback = true,
                "--window" if !options.window => options.window = true,
                "--cpu-ui" if !options.cpu_ui => options.cpu_ui = true,
                "--phone" if !options.phone => options.phone = true,
                arg if arg.starts_with("--accel=") && options.accel.is_none() => {
                    options.accel = Some(match &arg["--accel=".len()..] {
                        "auto" => Accel::Auto,
                        "kvm" => Accel::Kvm,
                        "whp" => Accel::Whp,
                        "software" => Accel::Software,
                        _ => return Err("expected --accel=auto|software|kvm|whp".into()),
                    })
                }
                _ => return Err(format!("unknown or duplicate boot option {option:?}")),
            }
        }
        if options.window && options.terminal {
            return Err("use either --window or --terminal".into());
        }
        if options.host_loopback && !options.network {
            return Err("--host-loopback needs --network".into());
        }
        if options.phone && !options.window {
            return Err("native --phone requires --window".into());
        }
        if options.window && !cfg!(feature = "window") {
            return Err("build with --features window for graphical output".into());
        }
        Ok(options)
    }
}

fn console_input(terminal: bool) -> Box<dyn Read + Send> {
    // dm 1.0 detaches stdin for aliases. Reopen its controlling console when requested.
    #[cfg(windows)]
    let name = "CONIN$";
    #[cfg(not(windows))]
    let name = "/dev/tty";
    if terminal && let Ok(file) = std::fs::File::open(name) {
        return Box::new(file);
    }
    Box::new(io::stdin())
}

pub(super) fn boot(kernel: &Path, disk: &Path, options: Options) -> Result<(), Error> {
    let start = Instant::now();
    let image = Image::load(kernel)?;
    eprintln!(
        "Orbita VM: direct boot {} · x86-64, entry {:#x}",
        kernel.display(),
        image.entry
    );
    let (tx, rx) = sync_channel(4096);
    let accel = options.accel.unwrap_or_default().resolve()?;
    eprintln!("Orbita VM: processor {accel:?}");
    let display = if options.phone {
        PHONE
    } else if options.window {
        DESKTOP
    } else {
        0
    };
    let (width, height) = dimensions(display);
    let (w, h) = (width as u32, height as u32);
    let gpu = Scanout::new(options.require_gpu, w, h)?;
    let net = net::Adapter::new(options.network, options.host_loopback)?;
    if options.network {
        eprintln!("Orbita VM: private Ethernet, DHCP 10.0.2.15, DNS 10.0.2.3");
        if options.host_loopback {
            eprintln!(
                "Orbita VM: --host-loopback allows guest access to host services on 127.0.0.1"
            );
        }
    }
    let compositor = if options.cpu_ui {
        None
    } else {
        match crate::scanout::desktop::Renderer::new(&gpu) {
            Ok(compositor) => Some(compositor),
            Err(error) => {
                eprintln!("Orbita VM: {error}, using the guest CPU compositor");
                None
            }
        }
    };
    let devices = Devices {
        compositor,
        composed: false,
        seen_composition: false,
        net,
        display,
        accel,
        #[cfg(feature = "window")]
        port: None,
        #[cfg(feature = "window")]
        offered: None,
        #[cfg(feature = "window")]
        resized: false,
        closing: None,
        gpu,
        disk: DiskImage::open_volume(disk, CAPACITY)?,
        input: rx,
        config: 0,
        cmos: 0,
        uart_lcr: 0,
        pit_start: Instant::now(),
        boot_start: start,
        status: false,
        frames: 0,
        frame_path: options.frame,
        exited: false,
    };
    #[cfg(feature = "window")]
    if options.window {
        let gpu = devices.gpu.clone();
        return window::run(&gpu, w, h, options.phone, move |port| {
            std::thread::spawn(move || {
                let mut devices = devices;
                devices.port = Some(port);
                run(image, devices).map_err(|error| error.to_string())
            })
        });
    }
    std::thread::spawn(move || {
        for byte in io::BufReader::new(console_input(options.terminal)).bytes() {
            let Ok(byte) = byte else { break };
            if tx.send(byte).is_err() {
                break;
            }
        }
    });
    run(image, devices)
}

fn run(image: Image, mut devices: Devices) -> Result<(), Error> {
    match devices.accel {
        #[cfg(feature = "software")]
        Accel::Software => return software::run(&image, devices),
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        Accel::Kvm => kvm::run(&image, &mut devices)?,
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        Accel::Whp => whp::run(&image, &mut devices)?,
        _ => return Err("requested processor unavailable".into()),
    }
    devices.done()
}

impl Devices {
    fn done(&self) -> Result<(), Error> {
        if !self.exited {
            return Err("guest stopped without shutdown".into());
        }
        eprintln!("Orbita VM: guest shutdown, {} Vulkan presents", self.frames);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_acceleration_and_profiles_before_boot() {
        let parse = |line: &str| {
            Options::parse(
                &line
                    .split_whitespace()
                    .map(OsString::from)
                    .collect::<Vec<_>>(),
            )
        };
        for bad in [
            "--accel=tcg",
            "--accel=kvm --accel=whp",
            "--phone",
            "--terminal --window",
            "--window --window",
            "--network --network",
            "--host-loopback",
            "--network --host-loopback --host-loopback",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(!parse("").unwrap().network);
        assert!(!parse("--network").unwrap().host_loopback);
        assert!(parse("--host-loopback --network").unwrap().host_loopback);
        assert_eq!(
            parse("--accel=software").unwrap().accel,
            Some(Accel::Software)
        );
        assert_eq!(
            parse("--window --phone --accel=auto").is_ok(),
            cfg!(feature = "window")
        );
    }

    #[test]
    fn saved_frame_is_binary_ppm_with_rgb_channels() {
        let path = std::env::temp_dir().join(format!("orbita-frame-{}.ppm", std::process::id()));
        save_ppm(&path, (1, 1), &[99, 58, 12, 255]).unwrap();
        assert_eq!(
            &std::fs::read(&path).unwrap(),
            b"P6\n1 1\n255\n\x0c\x3a\x63"
        );
        assert!(save_ppm(&path, (1, 1), &[0; 4]).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn pci_namespace_is_local_and_absent_functions_read_as_ones() {
        assert_eq!(pci_read(0x8000_1800, false), u32::MAX);
        assert_eq!(pci_read(0x8000_1800, true), 0x0004_fffe);
        assert_eq!(pci_read(0x8000_1808, true), 0x0200_0000);
        assert_eq!(pci_read(0x8000_1900, true), u32::MAX);
        assert_eq!(pci_read(0, false), u32::MAX);
        assert_eq!(pci_read(0x8000_0800, false), 0x0002_fffe);
        assert_eq!(pci_read(0x8000_0808, false), 0x0380_0000);
        assert_eq!(pci_read(0x8000_1008, false), 0x0180_0000);
        assert_eq!(pci_read(0x8000_0900, false), u32::MAX);
        assert_eq!(pci_read(0x8001_0000, false), u32::MAX);
    }
}
