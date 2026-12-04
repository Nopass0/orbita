//! Userspace Orbita machine. Unicorn supplies the x86 CPU only. All guest
//! devices, address space, disk access and display submissions live here.
use crate::{scanout::Scanout, vulkan};
use object::{Object, ObjectSection, read::pe::PeFile64};
use orbita_proto::vm::*;
use orbita_vm::disk::DiskImage;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::{Duration, Instant};
use unicorn_engine::{
    RegisterX86, Unicorn,
    unicorn_const::{Arch, Mode, Prot},
};

type Error = Box<dyn std::error::Error>;
const CAPACITY: u64 = 5 * 1024 * 1024 * 1024;
const PCI_VENDOR: u32 = 0xfffe; // Machine-local IDs, never forwarded to host config space.

struct Devices {
    gpu: Scanout,
    disk: DiskImage,
    input: Receiver<u8>,
    config: u32,
    cmos: u8,
    uart_lcr: u8,
    pit_start: Instant,
    status: bool,
    frame_path: Option<PathBuf>,
    frames: u64,
    exited: bool,
    error: Option<String>,
}

fn pci_read(address: u32) -> u32 {
    if address & 0x8000_0000 == 0 {
        return u32::MAX;
    }
    let slot = (address & 0x00ff_ff00) >> 8;
    let (device, class) = match slot {
        0 => (1, 0x060000),  // host bridge
        8 => (2, 0x038000),  // paravirtual display
        16 => (3, 0x018000), // paravirtual block
        _ => return u32::MAX,
    };
    match address & 0xfc {
        0 => (device << 16) | PCI_VENDOR,
        8 => class << 8,
        _ => 0,
    }
}

fn input(cpu: &mut Unicorn<Devices>, port: u32, size: usize) -> u32 {
    let d = cpu.get_data_mut();
    match port as u16 {
        0xcfc..=0xcff => pci_read(d.config) >> ((port - 0xcfc) * 8),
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
            Err(TryRecvError::Disconnected) => 256,
        },
        _ => 0,
    }
}

fn output(cpu: &mut Unicorn<Devices>, port: u32, size: usize, value: u32) -> Result<(), Error> {
    match port as u16 {
        0xcf8 if size == 4 => cpu.get_data_mut().config = value,
        0x3fb => cpu.get_data_mut().uart_lcr = value as u8,
        0x3f8 if cpu.get_data().uart_lcr & 0x80 == 0 => {
            let mut out = io::stdout().lock();
            out.write_all(&[value as u8])?;
            if value as u8 == b' ' || value as u8 == b'\n' {
                out.flush()?;
            }
        }
        0x70 => cpu.get_data_mut().cmos = (value & 0x7f) as u8,
        0x61 if value & 1 != 0 => cpu.get_data_mut().pit_start = Instant::now(),
        READ | WRITE if size == 4 => {
            let mut sector = [0; 512];
            let offset = u64::from(value) * 512;
            if offset >= cpu.get_data().disk.capacity() {
                cpu.get_data_mut().status = false;
            } else {
                if port == u32::from(READ) {
                    cpu.get_data_mut().disk.read_at(offset, &mut sector)?;
                    cpu.mem_write(BOUNCE, &sector)?;
                } else {
                    cpu.mem_read(BOUNCE, &mut sector)?;
                    cpu.get_data_mut().disk.write_at(offset, &sector)?;
                }
                cpu.get_data_mut().status = true;
            }
        }
        PRESENT | TRIANGLE if size == 4 && value == 1 => {
            let pixels = cpu.mem_read_as_vec(FRAME, WIDTH * HEIGHT * 4)?;
            let mut vertices = [0; 36];
            let triangle = if port == u32::from(TRIANGLE) {
                cpu.mem_read(VERTICES, &mut vertices)?;
                Some(&vertices)
            } else {
                None
            };
            let capture = triangle.is_none() && cpu.get_data().frame_path.is_some();
            let rendered =
                cpu.get_data()
                    .gpu
                    .draw(&pixels, triangle, capture || triangle.is_some())?;
            if let Some(image) = rendered {
                if triangle.is_some() {
                    cpu.mem_write(RESULT_FRAME, &image)?;
                } else if let Some(path) = cpu.get_data_mut().frame_path.take() {
                    vulkan::save_ppm(&path, (WIDTH as u32, HEIGHT as u32), &image)?;
                }
            }
            if triangle.is_none() {
                cpu.get_data_mut().frames += 1;
            }
        }
        EXIT if size == 4 && value == 0 => {
            cpu.get_data().disk.sync_all()?;
            cpu.get_data_mut().exited = true;
            cpu.emu_stop()?;
        }
        _ => {}
    }
    Ok(())
}

fn map_kernel(cpu: &mut Unicorn<Devices>, bytes: &[u8]) -> Result<u64, Error> {
    let pe = PeFile64::parse(bytes)?;
    if pe.architecture() != object::Architecture::X86_64 || pe.relative_address_base() != IMAGE_BASE
    {
        return Err("expected the x86-64 Orbita kernel at its preferred address".into());
    }
    let entry = pe
        .exports()?
        .into_iter()
        .find(|e| e.name() == ENTRY)
        .ok_or("kernel lacks the Orbita VM v1 direct entry")?
        .address();
    let mut executable_entry = false;
    for section in pe.sections() {
        let address = section.address();
        let len = section.size();
        if len == 0 {
            continue;
        }
        let end = address.checked_add(len).ok_or("invalid PE section")?;
        if address < IMAGE_BASE || end > IMAGE_BASE + IMAGE_LIMIT || address % 4096 != 0 {
            return Err("PE section outside the kernel region or misaligned".into());
        }
        let data = section.data()?;
        if data.len() as u64 > len {
            return Err("invalid PE data length".into());
        }
        let object::SectionFlags::Coff { characteristics } = section.flags() else {
            return Err("invalid PE flags".into());
        };
        let mut perm = Prot::READ;
        if characteristics & object::pe::IMAGE_SCN_MEM_EXECUTE != 0 {
            perm |= Prot::EXEC;
            executable_entry |= (address..address + data.len() as u64).contains(&entry);
        }
        if characteristics & object::pe::IMAGE_SCN_MEM_WRITE != 0 {
            perm |= Prot::WRITE;
        }
        cpu.mem_map(address, len.next_multiple_of(4096), perm)?;
        cpu.mem_write(address, data)?;
    }
    if !executable_entry {
        return Err("VM entry outside loaded code".into());
    }
    Ok(entry)
}

#[derive(Default)]
pub(super) struct Options {
    frame: Option<PathBuf>,
    require_gpu: bool,
    terminal: bool,
}
impl Options {
    pub(super) fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(option) = args.next() {
            match option.as_str() {
                "--frame" if options.frame.is_none() => {
                    options.frame = Some(args.next().ok_or("--frame needs a new PPM path")?.into())
                }
                "--require-gpu" => options.require_gpu = true,
                "--terminal" => options.terminal = true,
                _ => return Err(format!("unknown boot option {option}")),
            }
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
    let bytes = std::fs::read(kernel)?;
    if bytes.len() > IMAGE_LIMIT as usize {
        return Err("kernel image too large".into());
    }
    let (tx, rx) = sync_channel(4096);
    let gpu = Scanout::new(options.require_gpu)?;
    let mut label = [0u8; 256];
    let mut end = gpu.adapter.len().min(255);
    while !gpu.adapter.is_char_boundary(end) {
        end -= 1;
    }
    label[..end].copy_from_slice(&gpu.adapter.as_bytes()[..end]);
    let devices = Devices {
        gpu,
        disk: DiskImage::open_volume(disk, CAPACITY)?,
        input: rx,
        config: 0,
        cmos: 0,
        uart_lcr: 0,
        pit_start: Instant::now(),
        status: false,
        frames: 0,
        frame_path: options.frame,
        exited: false,
        error: None,
    };
    let mut cpu = Unicorn::new_with_data(Arch::X86, Mode::MODE_64, devices)?;
    let entry = map_kernel(&mut cpu, &bytes)?;
    cpu.mem_map(0, RAM_END, Prot::ALL)?;
    cpu.mem_map(RAM_END, 1024 * 1024, Prot::ALL)?; // native application region
    // The existing kernel probes the architectural APIC MMIO pages during startup.
    cpu.mem_map(0xfee0_0000, 4096, Prot::READ | Prot::WRITE)?;
    cpu.mem_map(0xfec0_0000, 4096, Prot::READ | Prot::WRITE)?;
    cpu.mem_write(ADAPTER_NAME, &label)?;
    cpu.reg_write(RegisterX86::RSP, STACK_TOP - 40)?;
    cpu.reg_write(RegisterX86::RCX, COOKIE)?;
    cpu.reg_write(RegisterX86::CR4, 0x600)?; // OSFXSR, OSXMMEXCPT for the SSE2 kernel
    cpu.add_insn_in_hook(input)?;
    cpu.add_insn_out_hook(|cpu, port, size, value| {
        if let Err(e) = output(cpu, port, size, value) {
            cpu.get_data_mut().error = Some(e.to_string());
            let _ = cpu.emu_stop();
        }
    })?;
    std::thread::spawn(move || {
        for byte in io::BufReader::new(console_input(options.terminal)).bytes() {
            let Ok(byte) = byte else { break };
            if tx.send(byte).is_err() {
                break;
            }
        }
    });
    let outcome = cpu.emu_start(entry, 0, 0, 0);
    if let Some(error) = cpu.get_data_mut().error.take() {
        return Err(error.into());
    }
    if !cpu.get_data().exited {
        return Err(format!(
            "guest stopped at RIP={:#x}: {outcome:?}",
            cpu.reg_read(RegisterX86::RIP)?
        )
        .into());
    }
    outcome?;
    eprintln!(
        "Orbita VM: guest shutdown, {} Vulkan presents",
        cpu.get_data().frames
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pci_namespace_is_local_and_absent_functions_read_as_ones() {
        assert_eq!(pci_read(0), u32::MAX);
        assert_eq!(pci_read(0x8000_0800), 0x0002_fffe);
        assert_eq!(pci_read(0x8000_0808), 0x0380_0000);
        assert_eq!(pci_read(0x8000_1008), 0x0180_0000);
        assert_eq!(pci_read(0x8000_0900), u32::MAX);
        assert_eq!(pci_read(0x8001_0000), u32::MAX);
    }
}
