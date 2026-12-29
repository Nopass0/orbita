//! AHCI (SATA) host controller driver.
//!
//! Drives one port of an AHCI HBA in DMA mode: IDENTIFY DEVICE,
//! READ DMA EXT (0x25) and WRITE DMA EXT (0x35).
//!
//! Register layout note: mapped empirically against QEMU's ICH9 AHCI —
//! the port block (base = ABAR + 0x100 + 0x80*N) keeps PxCLB/PxFB at the
//! front, with PxCI at +0x10, PxTFD at +0x20 and PxSIG at +0x24. The
//! firmware leaves the port engine running with a valid command list,
//! so this driver reuses that configuration instead of re-initializing
//! the engine: it fills command slot 0 and pokes PxCI.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

// The command list starts on a 1 KiB boundary. The following offsets
// also align the 256-byte FIS buffer and 128-byte-aligned command table.
const DMA_ALIGNMENT: usize = 1024;
const FIS_OFFSET: usize = 1024;
const TABLE_OFFSET: usize = FIS_OFFSET + 256;
const TABLE_BYTES: usize = 512;
const SECTOR_BYTES: usize = 512;
const MAX_SECTORS: u16 = 128;
const BATCH_BYTES: usize = 256 << 10;
const PAIRED_BYTES: usize = 2 * BATCH_BYTES;
const QUAD_BYTES: usize = 4 * BATCH_BYTES;
const PRD_BYTES: usize = 4 << 20;
#[cfg(feature = "paired-buffer")]
mod paired;
const _: () = assert!(QUAD_BYTES <= PRD_BYTES && QUAD_BYTES / SECTOR_BYTES <= u16::MAX as usize);
const DATA_OFFSET: usize = TABLE_OFFSET + TABLE_BYTES;
const DMA_BYTES: usize = (DMA_ALIGNMENT - 1) + DATA_OFFSET + MAX_SECTORS as usize * SECTOR_BYTES;

fn aligned_dma_offset(base: usize) -> usize {
    base.wrapping_neg() & (DMA_ALIGNMENT - 1)
}

// The optional buffer can use two PRDs in one command. Keep the existing
// single-PRD fallback on the larger side of a 4 MiB boundary.
fn batch_window(address: usize, capacity: usize) -> Option<(usize, usize)> {
    if !address.is_multiple_of(2) || address.checked_add(capacity).is_none() {
        return None;
    }
    if matches!(capacity, BATCH_BYTES | PAIRED_BYTES | QUAD_BYTES) {
        return Some((0, capacity));
    }
    if capacity > BATCH_BYTES {
        return None;
    }
    let before = PRD_BYTES - address % PRD_BYTES;
    let after = capacity.saturating_sub(before);
    let (offset, usable) = if after > before {
        (before, after)
    } else {
        (0, before.min(capacity))
    };
    let usable = usable / SECTOR_BYTES * SECTOR_BYTES;
    (usable > 0).then_some((offset, usable))
}

// Only the optional batch window admits transfers larger than 64 KiB.
// A PRD may end between sectors, but must contain whole 16-bit words.
// At most one boundary can fall inside a batch.
fn first_prd_bytes(address: usize, bytes: usize) -> usize {
    if bytes > MAX_SECTORS as usize * SECTOR_BYTES {
        bytes.min(PRD_BYTES - address % PRD_BYTES)
    } else {
        bytes
    }
}

fn batch_fits(lba: u32, bytes: usize, sectors: u64) -> bool {
    (bytes <= BATCH_BYTES || matches!(bytes, PAIRED_BYTES | QUAD_BYTES)) && bytes.is_multiple_of(SECTOR_BYTES)
        && (bytes == 0 || u64::from(lba) + (bytes / SECTOR_BYTES) as u64 <= sectors.min(1 << 32))
}

fn dma_addressable(address: usize, bytes: usize, dma64: bool) -> bool {
    bytes != 0 && address.checked_add(bytes - 1).is_some_and(|last| dma64 || last <= u32::MAX as usize)
}

// A batch can use several commands if the optional window was unavailable.
// The caller has validated both lengths.
fn batch_commands(
    lba: u32,
    bytes: usize,
    usable: usize,
    work: &mut dyn FnMut(),
    mut transfer: impl FnMut(u64, usize, Option<&mut dyn FnMut()>) -> bool,
) -> bool {
    let mut first = Some(work);
    for offset in (0..bytes).step_by(usable) {
        let at = u64::from(lba) + (offset / SECTOR_BYTES) as u64;
        if !transfer(at, (bytes - offset).min(usable), first.take()) {
            return false;
        }
    }
    true
}

// Keep the command list, FIS area and normal 64 KiB buffer pinned in their
// original allocation. A missing optional window falls back to ordinary reads.
fn batch_memory(dma64: bool, bytes: usize) -> Vec<u16> {
    debug_assert!(matches!(bytes, BATCH_BYTES | PAIRED_BYTES | QUAD_BYTES));
    let mut memory = Vec::new();
    let words = bytes / core::mem::size_of::<u16>();
    if memory.try_reserve_exact(words).is_err() {
        return memory;
    }
    if !dma_addressable(memory.as_ptr() as usize, bytes, dma64) {
        return Vec::new();
    }
    memory.resize(words, 0);
    memory
}

// --- HBA register offsets (bytes) ---
const REG_GHC: usize = 0x04;
const REG_PI: usize = 0x0C;

// --- Port register offsets relative to 0x100 + 0x80 * port ---
// Matches QEMU's ahci.c register map (PxIS/PxIE sit before PxCMD).
const REG_PXCLB_OFF: usize = 0x00;
const REG_PXFB_OFF: usize = 0x08;
const REG_PXIS_OFF: usize = 0x10;
#[allow(dead_code)]
const REG_PXIE_OFF: usize = 0x14;
const REG_PXCMD_OFF: usize = 0x18;
const REG_PXTFD_OFF: usize = 0x20;
const REG_PXSIG_OFF: usize = 0x24;
const REG_PXSERR_OFF: usize = 0x30;
const REG_PXCI_OFF: usize = 0x38;

// --- PxCMD bits ---
const PXCMD_ST: u32 = 1 << 0;
const PXCMD_FRE: u32 = 1 << 4;
const PXCMD_FR: u32 = 1 << 14;
const PXCMD_RUNNING: u32 = 1 << 15;

// --- ATA commands ---
const CMD_IDENTIFY: u8 = 0xEC;
const CMD_READ_DMA_EXT: u8 = 0x25;
const CMD_WRITE_DMA_EXT: u8 = 0x35;

/// SATA signature of a SATA disk (vs ATAPI/enclosure).
const SIG_SATA: u32 = 0x0000_0101;

/// Task-file "ready, no error" value.
#[allow(dead_code)]
const TFD_READY: u32 = 0x50;

/// Physical kind of a storage medium, detected from IDENTIFY data
/// (rotation rate) or the bus type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageKind {
    /// Rotating magnetic disk (spindle).
    Hdd { rpm: u16 },
    /// Non-rotating flash (SSD / eMMC).
    Ssd,
    /// Removable SATA medium.
    Removable,
    /// NVMe controller (PCI class 01/08).
    Nvme,
    /// USB mass-storage flash stick.
    UsbFlash,
    /// RAM-backed disk.
    RamDisk,
    /// Kind not determinable.
    Unknown,
}

impl StorageKind {
    pub fn label(&self) -> String {
        match self {
            StorageKind::Hdd { rpm } => format!("hdd-{rpm}rpm"),
            StorageKind::Ssd => String::from("ssd"),
            StorageKind::Removable => String::from("removable"),
            StorageKind::Nvme => String::from("nvme"),
            StorageKind::UsbFlash => String::from("usb-flash"),
            StorageKind::RamDisk => String::from("ramdisk"),
            StorageKind::Unknown => String::from("unknown"),
        }
    }

    /// Classifies from IDENTIFY word 217 (nominal media rotation rate):
    /// 0x0001 = non-rotating, 0x0000 = not reported, else RPM.
    pub fn from_identify(words: &[u16]) -> Self {
        match words.get(217).copied().unwrap_or(0) {
            0x0001 => StorageKind::Ssd,
            0x0000 => StorageKind::Unknown,
            rpm if rpm >= 0x0401 => StorageKind::Hdd { rpm },
            _ => StorageKind::Unknown,
        }
    }
}

/// One AHCI port driving a SATA disk, reusing the firmware's engine setup.
pub struct AhciDisk {
    port_regs: *mut u32,
    /// Firmware-configured command list base (physical == virtual).
    cmd_list: *mut u8,
    /// Our command table + data buffer, kept alive here.
    #[allow(dead_code)]
    dma_memory: Vec<u8>,
    dma64: bool,
    batch: Option<Vec<u16>>,
    cmd_table: *mut u8,
    port_index: usize,
    sectors: u64,
    kind: StorageKind,
    qemu_disk: bool,
}

// ATA IDENTIFY stores the model in words 27..47, big-endian per word.
// Restrict automatic first-boot provisioning to the emulator's model.
fn is_qemu_disk(words: &[u16]) -> bool {
    let Some(model) = words.get(27..47) else { return false };
    model.iter().copied().flat_map(u16::to_be_bytes).eq(*b"QEMU HARDDISK                           ")
}

// The driver only touches plain memory and volatile MMIO.
unsafe impl Send for AhciDisk {}

/// Errors during AHCI bring-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AhciError {
    PortNotImplemented,
    NoDiskSignature,
    FirmwareCommandListMissing,
    CommandStuck,
    EngineTimeout,
    IdentifyFailed,
    IoFailed,
}

/// Kernel-side diagnostic hook, assigned by the kernel at boot.
static mut DEBUG_HOOK: Option<fn(core::fmt::Arguments<'_>)> = None;

/// Пауза между опросами регистров контроллера.
///
/// Каждое чтение MMIO под гипервизором (QEMU WHPX/KVM) — выход из ВМ с
/// захватом глобальной блокировки QEMU. Непрерывный опрос не даёт главному
/// потоку QEMU завершить сам ввод-вывод: диск «тормозит», окно «не отвечает».
/// ~200 инструкций `pause` (≈1 мкс) между чтениями снимают эту конкуренцию.
#[inline]
fn backoff() {
    for _ in 0..200 {
        core::hint::spin_loop();
    }
}

pub fn set_debug_hook(hook: fn(core::fmt::Arguments<'_>)) {
    unsafe { DEBUG_HOOK = Some(hook) }
}

pub fn debug_log(args: core::fmt::Arguments<'_>) {
    unsafe {
        if let Some(hook) = DEBUG_HOOK {
            hook(args);
        }
    }
}

impl AhciDisk {
    /// Whether ATA IDENTIFY reported the exact virtual disk model for QEMU.
    /// This is a provisioning guard, not proof of disk identity.
    pub fn is_emulated_disk(&self) -> bool {
        self.qemu_disk
    }

    /// Brings up `port` of the HBA at `hba_base` (physical == virtual
    /// under the firmware identity mapping). `Ok(None)` means the port
    /// exists but holds no SATA disk.
    pub fn probe(hba_base: u64, port: usize) -> Result<Option<Self>, AhciError> {
        let hba = hba_base as *mut u32;

        // Keep GHC.AE set (AHCI enable).
        unsafe { hba.add(REG_GHC / 4).write_volatile(1 << 31) };

        let pi = unsafe { hba.add(REG_PI / 4).read_volatile() };
        if pi & (1 << port) == 0 {
            return Err(AhciError::PortNotImplemented);
        }

        let port_regs = unsafe { hba.add((0x100 + 0x80 * port) / 4) };
        let sig = unsafe { port_regs.add(REG_PXSIG_OFF / 4).read_volatile() };
        if sig != SIG_SATA {
            return Ok(None);
        }

        // Reserve the full transfer buffer plus worst-case alignment padding.
        let mut dma = vec![0u8; DMA_BYTES];
        let base = dma.as_mut_ptr();
        let aligned = aligned_dma_offset(base as usize);
        // SAFETY: DMA_BYTES includes the worst alignment padding, all
        // structures and the maximum supported transfer length.
        let (cmd_list, fis_rx, cmd_table) = unsafe {
            (base.add(aligned), base.add(aligned + FIS_OFFSET), base.add(aligned + TABLE_OFFSET))
        };

        unsafe {
            // Stop the engine, wait for CR/FR to clear.
            let cmd = port_regs.add(REG_PXCMD_OFF / 4).read_volatile();
            port_regs
                .add(REG_PXCMD_OFF / 4)
                .write_volatile(cmd & !(PXCMD_ST | PXCMD_FRE));
            let mut waited = 0;
            loop {
                let cmd = port_regs.add(REG_PXCMD_OFF / 4).read_volatile();
                if cmd & (PXCMD_RUNNING | PXCMD_FR) == 0 || waited > 1_000_000 {
                    break;
                }
                waited += 1;
                backoff();
            }
            // Ack interrupts, clear errors, install our structures.
            let is = port_regs.add(REG_PXIS_OFF / 4).read_volatile();
            port_regs.add(REG_PXIS_OFF / 4).write_volatile(is);
            port_regs.add(REG_PXSERR_OFF / 4).write_volatile(0xFFFF_FFFF);
            port_regs.add(REG_PXCLB_OFF / 4).write_volatile(cmd_list as u32);
            port_regs.add(REG_PXCLB_OFF / 4 + 1).write_volatile((cmd_list as u64 >> 32) as u32);
            port_regs.add(REG_PXFB_OFF / 4).write_volatile(fis_rx as u32);
            port_regs.add(REG_PXFB_OFF / 4 + 1).write_volatile((fis_rx as u64 >> 32) as u32);
            core::ptr::write_bytes(cmd_list, 0, 0x400);
            core::ptr::write_bytes(fis_rx, 0, 0x100);

            // Restart: FRE then ST, wait for FR/CR.
            port_regs
                .add(REG_PXCMD_OFF / 4)
                .write_volatile(PXCMD_FRE | PXCMD_ST);
            let mut waited = 0;
            loop {
                let cmd = port_regs.add(REG_PXCMD_OFF / 4).read_volatile();
                if cmd & (PXCMD_RUNNING | PXCMD_FR) != 0 || waited > 1_000_000 {
                    break;
                }
                waited += 1;
                backoff();
            }
            // QEMU raises TFES/DHRS via an initial D2H FIS when the
            // engines come on; drain those stale bits before any command.
            let stale = port_regs.add(REG_PXIS_OFF / 4).read_volatile();
            port_regs.add(REG_PXIS_OFF / 4).write_volatile(stale);

            let cmd_now = port_regs.add(REG_PXCMD_OFF / 4).read_volatile();
            debug_log(format_args!(
                "ahci port {}: engine cmd=0x{:08x} clb={:#x} fb={:#x}",
                port,
                cmd_now,
                cmd_list as usize,
                fis_rx as usize
            ));
            if cmd_now & (PXCMD_RUNNING | PXCMD_FR) == 0 {
                return Err(AhciError::EngineTimeout);
            }
        }

        let mut disk = Self {
            port_regs,
            cmd_list,
            dma_memory: dma,
            // CAP.S64A determines whether the optional data PRD may use DBAU.
            dma64: unsafe { hba.read_volatile() } & (1 << 31) != 0,
            batch: None,
            cmd_table,
            port_index: port,
            sectors: 0,
            kind: StorageKind::Unknown,
            qemu_disk: false,
        };
        unsafe { disk.identify() }.map_err(|_| AhciError::IdentifyFailed)?;
        debug_log(format_args!(
            "ahci port {}: identified, sectors={}",
            port, disk.sectors
        ));
        Ok(Some(disk))
    }

    pub fn port(&self) -> usize {
        self.port_index
    }

    pub fn sector_count(&self) -> u64 {
        self.sectors
    }

    /// Detected medium kind (HDD rpm / SSD / ...).
    pub fn storage_kind(&self) -> StorageKind {
        self.kind
    }

    /// Total capacity in bytes.
    pub fn capacity_bytes(&self) -> u64 {
        self.sectors * 512
    }

    /// Scratch data buffer inside `dma_memory`, right after the table.
    fn data_buffer(&mut self) -> *mut u8 {
        unsafe { self.cmd_table.add(TABLE_BYTES) }
    }

    unsafe fn identify(&mut self) -> Result<(), AhciError> {
        let buffer = self.data_buffer();
        let ok = unsafe { self.execute(CMD_IDENTIFY, 0, 1, buffer) };
        if !ok {
            return Err(AhciError::IdentifyFailed);
        }
        let words = unsafe { core::slice::from_raw_parts(buffer as *const u16, 256) };
        self.kind = StorageKind::from_identify(words);
        self.qemu_disk = is_qemu_disk(words);
        // Diagnostics: PRDBC (bytes transferred) + first identify words.
        {
            let header = self.cmd_list as *mut u32;
            let prdbc = unsafe { header.add(1).read_volatile() };
            let tfd = unsafe { self.port_regs.add(REG_PXTFD_OFF / 4).read_volatile() };
            debug_log(format_args!(
                "ahci identify: prdbc={} tfd=0x{:08x} w0=0x{:04x} w5=0x{:04x} w60=0x{:04x} w100=0x{:04x}",
                prdbc, tfd, words[0], words[5], words[60], words[100]
            ));
        }
        self.sectors = ((words[103] as u64) << 48)
            | ((words[102] as u64) << 32)
            | ((words[101] as u64) << 16)
            | words[100] as u64;
        if self.sectors == 0 {
            self.sectors = (words[61] as u64) << 16 | words[60] as u64;
        }
        Ok(())
    }

    /// Capacity of the contiguous bounce buffer, in 512-byte sectors.
    pub const READ_SECTORS: usize = MAX_SECTORS as usize;

    /// Reads `count` sectors starting at `lba` into `buf` (512*count bytes).
    pub fn read_sectors(&mut self, lba: u64, count: u16, buf: &mut [u8]) -> bool {
        if buf.len() < count as usize * SECTOR_BYTES || count == 0 || count > MAX_SECTORS {
            return false;
        }
        let scratch = self.data_buffer();
        if !unsafe { self.execute(CMD_READ_DMA_EXT, lba, count, scratch) } {
            return false;
        }
        unsafe { core::ptr::copy_nonoverlapping(scratch as *const u8, buf.as_mut_ptr(), count as usize * SECTOR_BYTES) };
        true
    }

    /// Maximum sectors in an ordinary batch without a reserved paired window.
    pub const BATCH_SECTORS: usize = BATCH_BYTES / SECTOR_BYTES;

    /// One large READ DMA EXT in the existing optional window. None
    /// declines before any command. Only that case permits a small read.
    #[cfg(feature = "archive-batch")]
    pub fn try_read_one_batch(&mut self, lba: u32, buf: &mut [u8]) -> Option<bool> {
        self.try_read_one_batch_with(lba, buf, &mut || {})
    }

    #[cfg(feature = "archive-batch")]
    fn try_read_one_batch_with(
        &mut self,
        lba: u32,
        buf: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Option<bool> {
        if buf.len() <= Self::READ_SECTORS * SECTOR_BYTES || buf.len() > BATCH_BYTES
            || !batch_fits(lba, buf.len(), self.sectors)
        {
            return Some(false);
        }
        let dma64 = self.dma64;
        self.batch.get_or_insert_with(|| batch_memory(dma64, BATCH_BYTES));
        if !self.has_window(BATCH_BYTES) {
            return None;
        }
        // Each full optional window supports all requests up to BATCH_BYTES,
        // including those crossing a PRD boundary. Reuse the normal status
        // and PRDBC gate and never expose a short result or reissue a failure.
        Some(self.read_batch_with_work(lba, buf, work))
    }

    /// Read up to 256 KiB from a consecutive range of 512-byte sectors.
    /// Only large requests allocate a separate DMA window. If that fails,
    /// use normal requests. Never retry a failed or incomplete DMA command.
    pub fn read_batch(&mut self, lba: u32, buf: &mut [u8]) -> bool {
        self.read_batch_with_work(lba, buf, &mut || {})
    }

    /// The callback can run during the first DMA transfer. The previous
    /// input it owns must be independent of this destination and the disk.
    pub fn read_batch_with_work(
        &mut self,
        lba: u32,
        buf: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> bool {
        if buf.len() > BATCH_BYTES {
            return false;
        }
        let mut filled = 0;
        self.stream_batch(lba, buf.len(), work, &mut |chunk| {
            let end = filled + chunk.len();
            buf[filled..end].copy_from_slice(chunk);
            filled = end;
            true
        })
    }

    /// Opt in to 512 KiB streaming requests before the first large read.
    /// This reserves memory only, without issuing any device command. On
    /// allocation or DMA address failure retain the ordinary 256 KiB path.
    /// An existing window is never moved, replaced or grown, even after
    /// an interrupted request.
    pub fn prepare_paired_reads(&mut self) -> bool {
        self.prepare_paired_with(batch_memory)
    }

    fn prepare_paired_with(&mut self, mut reserve: impl FnMut(bool, usize) -> Vec<u16>) -> bool {
        let dma64 = self.dma64;
        self.batch.get_or_insert_with(|| {
            let pair = reserve(dma64, PAIRED_BYTES);
            if pair.is_empty() { reserve(dma64, BATCH_BYTES) } else { pair }
        });
        self.has_window(PAIRED_BYTES)
    }

    /// Reserve a 1 MiB streaming window before the first large read. On a
    /// failed reservation, [Self::prepare_paired_reads] remains available.
    /// Never replace existing storage, even after a failed command.
    pub fn prepare_quad_reads(&mut self) -> bool {
        self.prepare_quad_with(batch_memory)
    }

    fn prepare_quad_with(&mut self, reserve: impl FnOnce(bool, usize) -> Vec<u16>) -> bool {
        if self.batch.is_none() {
            let window = reserve(self.dma64, QUAD_BYTES);
            if !window.is_empty() {
                self.batch = Some(window);
            }
        }
        self.has_window(QUAD_BYTES)
    }

    fn has_window(&self, bytes: usize) -> bool {
        // Inspect only the allocation's metadata. A timed-out DMA may
        // still own its bytes, so do not borrow its data to query the size.
        self.batch.as_ref().is_some_and(|words| {
            words.len() >= bytes / core::mem::size_of::<u16>()
        })
    }

    /// Read up to 256 KiB in whole sectors into this disk's DMA window.
    /// [Self::prepare_paired_reads] also admits exactly 512 KiB.
    /// [Self::prepare_quad_reads] admits exactly 512 KiB or 1 MiB.
    /// Each such request uses a single READ DMA EXT in the same slot.
    /// Run `work` once after issuing the first command and before polling it.
    /// This callback should perform bounded CPU work independent of the disk.
    /// An empty request succeeds without invoking either callback.
    ///
    /// Borrow each complete transfer in order through `receive`. The window
    /// is reused when the callback returns. A device error, short transfer or
    /// `false` from the receiver stops the batch immediately and returns
    /// `false`. Earlier callbacks may already have run on a failed batch.
    pub fn stream_batch(
        &mut self,
        lba: u32,
        bytes: usize,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&[u8]) -> bool,
    ) -> bool {
        if !batch_fits(lba, bytes, self.sectors)
            || (bytes > BATCH_BYTES && !self.has_window(bytes))
        {
            return false;
        }
        if bytes == 0 {
            return true;
        }
        let normal = Self::READ_SECTORS * SECTOR_BYTES;
        let mut base = self.data_buffer();
        let mut capacity = normal;
        if bytes > normal {
            let dma64 = self.dma64;
            let memory = self.batch.get_or_insert_with(|| batch_memory(dma64, BATCH_BYTES));
            if !memory.is_empty() {
                capacity = memory.len() * core::mem::size_of::<u16>();
                base = memory.as_mut_ptr().cast::<u8>();
            }
        }
        let Some((offset, usable)) = batch_window(base as usize, capacity) else {
            return false;
        };
        // SAFETY: the returned span lies inside a pinned allocation owned by
        // this disk. Neither allocation moves while issuing a DMA command.
        let scratch = unsafe { base.add(offset) };
        if !dma_addressable(scratch as usize, usable, self.dma64) {
            return false;
        }
        batch_commands(lba, bytes, usable, work, |at, len, first| {
            let count = (len / SECTOR_BYTES) as u16;
            // SAFETY: the entire range was checked above. Each command
            // targets only the disk's own window. Never lend its contents
            // until completion, device status and slot 0's PRDBC agree.
            let complete = unsafe {
                self.execute_with_work(CMD_READ_DMA_EXT, at, count, scratch, first)
                    && self.cmd_list.cast::<u32>().add(1).read_volatile() == len as u32
            };
            if !complete {
                return false;
            }
            // SAFETY: the completed span is initialized and the borrow
            // ends before the next DMA can reuse the same storage.
            receive(unsafe { core::slice::from_raw_parts(scratch, len) })
        })
    }

    /// Writes `count` sectors starting at `lba` from `buf`.
    pub fn write_sectors(&mut self, lba: u64, count: u16, buf: &[u8]) -> bool {
        if buf.len() < count as usize * SECTOR_BYTES || count == 0 || count > 8 {
            return false;
        }
        let scratch = self.data_buffer();
        unsafe { core::ptr::copy_nonoverlapping(buf.as_ptr(), scratch, count as usize * SECTOR_BYTES) };
        unsafe { self.execute(CMD_WRITE_DMA_EXT, lba, count, scratch) }
    }

    /// Issue a single command and wait for completion.
    unsafe fn execute(&mut self, command: u8, lba: u64, count: u16, buffer: *mut u8) -> bool {
        unsafe { self.execute_with_work(command, lba, count, buffer, None) }
    }

    // The disk retains exclusive ownership of all DMA storage throughout
    // the command, including while the caller works on unrelated bytes.
    unsafe fn execute_with_work(
        &mut self,
        command: u8,
        lba: u64,
        count: u16,
        buffer: *mut u8,
        work: Option<&mut dyn FnMut()>,
    ) -> bool {
        unsafe {
            // --- Command table: H2D Register FIS (5 dwords) + PRDT. ---
            // The FIS packs bytewise: each dword holds FOUR FIS bytes
            // (little-endian), not one field per dword.
            core::ptr::write_bytes(self.cmd_table, 0, 0x200);
            let table = self.cmd_table as *mut u32;
            let fis = table;
            // DW0 = [type=0x27, flags=C bit, command, features].
            fis.add(0).write_volatile(0x27 | (0x80 << 8) | ((command as u32) << 16));
            // DW1 = [lba 7:0, lba 15:8, lba 23:16, device (LBA bit 6)].
            fis.add(1).write_volatile(
                (lba & 0xFF) as u32
                    | (((lba >> 8) & 0xFF) as u32) << 8
                    | (((lba >> 16) & 0xFF) as u32) << 16
                    | (0x40u32 << 24),
            );
            // DW2 = [lba 31:24, lba 39:32, lba 47:40, features 15:8].
            fis.add(2).write_volatile(
                (((lba >> 24) & 0xFF) as u32)
                    | (((lba >> 32) & 0xFF) as u32) << 8
                    | (((lba >> 40) & 0xFF) as u32) << 16,
            );
            // DW3 = [sector count, count exp, reserved, control].
            fis.add(3).write_volatile(count as u32);

            // The existing command table has room for both PRDs. Keep the
            // sector count and PRDBC checks for the entire transfer.
            let prdt = self.cmd_table.add(0x80) as *mut u32;
            let bytes = count as usize * SECTOR_BYTES;
            let first = first_prd_bytes(buffer as usize, bytes);
            prdt.add(0).write_volatile(buffer as u32);
            prdt.add(1).write_volatile((buffer as u64 >> 32) as u32);
            prdt.add(3).write_volatile(first as u32 - 1);
            let entries = if first < bytes {
                let next = buffer.add(first);
                prdt.add(4).write_volatile(next as u32);
                prdt.add(5).write_volatile((next as u64 >> 32) as u32);
                prdt.add(7).write_volatile((bytes - first) as u32 - 1);
                2
            } else {
                1
            };

            // --- Command header slot 0. ---
            let header = self.cmd_list as *mut u32;
            let write_bit = if command == CMD_WRITE_DMA_EXT { 1 << 6 } else { 0 };
            header.write_volatile(5 | (entries << 16) | write_bit);
            header.add(1).write_volatile(0);
            header.add(2).write_volatile(self.cmd_table as u32);
            header.add(3).write_volatile((self.cmd_table as u64 >> 32) as u32);
            // (Покомандный отладочный вывод убран: при форматировании диска
            // на 10 ГБ он превращал тысячи записей секторов в минуты.)

            // --- Start the engine (ST) if the firmware left it stopped,
            //     keeping FIS receive (FRE) enabled. ---
            let cmd = self.port_regs.add(REG_PXCMD_OFF / 4).read_volatile();
            if cmd & (PXCMD_ST | PXCMD_FRE) != (PXCMD_ST | PXCMD_FRE) {
                self.port_regs
                    .add(REG_PXCMD_OFF / 4)
                    .write_volatile(cmd | PXCMD_ST | PXCMD_FRE);
            }

            // --- Issue slot 0; completion = PxIS bits (D2H FIS received /
            // PIO setup), error = TFES. PxCI alone proved unreliable. ---
            const IS_DHRS: u32 = 1 << 0; // device to host FIS received
            const IS_PSS: u32 = 1 << 1; // PIO setup FIS received
            const IS_TFES: u32 = 1 << 30; // task file error
            // Ack stale status first.
            let is = self.port_regs.add(REG_PXIS_OFF / 4).read_volatile();
            self.port_regs.add(REG_PXIS_OFF / 4).write_volatile(is);
            self.port_regs.add(REG_PXCI_OFF / 4).write_volatile(1);
            if let Some(work) = work {
                work();
            }
            let mut ticks = 0;
            loop {
                let is = self.port_regs.add(REG_PXIS_OFF / 4).read_volatile();
                if is & (IS_DHRS | IS_PSS) != 0 {
                    // Command finished; ack the status bits.
                    self.port_regs.add(REG_PXIS_OFF / 4).write_volatile(is);
                    break;
                }
                if is & IS_TFES != 0 {
                    // TFES also fires from the engine-start D2H; only a
                    // real failure if no completion arrives alongside.
                    // Ack and keep waiting for DHRS/PSS.
                    self.port_regs.add(REG_PXIS_OFF / 4).write_volatile(is);
                }
                ticks += 1;
                if ticks > 40_000_000 {
                    let ci = self.port_regs.add(REG_PXCI_OFF / 4).read_volatile();
                    debug_log(format_args!(
                        "ahci: command 0x{:02x} timed out is=0x{:08x} ci=0x{:08x} tfd=0x{:08x}",
                        command,
                        is,
                        ci,
                        self.port_regs.add(REG_PXTFD_OFF / 4).read_volatile()
                    ));
                    return false;
                }
                backoff();
            }
            let tfd = self.port_regs.add(REG_PXTFD_OFF / 4).read_volatile();
            if tfd & 0x01 != 0 {
                debug_log(format_args!(
                    "ahci: command 0x{:02x} finished with error tfd=0x{:08x}",
                    command, tfd
                ));
                return false;
            }
            true
        }
    }
}


#[cfg(test)]
mod dma_layout_tests {
    use super::*;

    // Host-only command list, DMA window and port registers. No device is
    // probed. Force the 64 KiB fallback so a large request always splits.
    pub(super) fn memory_disk(registers: &mut [u32; 32]) -> AhciDisk {
        let mut memory = vec![0u8; DMA_BYTES];
        let base = memory.as_mut_ptr();
        // SAFETY: same allocation and alignment as AhciDisk::probe.
        let cmd_list = unsafe { base.add(aligned_dma_offset(base as usize)) };
        AhciDisk {
            port_regs: registers.as_mut_ptr(),
            cmd_list,
            dma_memory: memory,
            dma64: true,
            batch: Some(Vec::new()),
            // SAFETY: the aligned command table lies inside memory.
            cmd_table: unsafe { cmd_list.add(TABLE_OFFSET) },
            port_index: 0,
            sectors: 1024,
            kind: StorageKind::RamDisk,
            qemu_disk: false,
        }
    }

    #[test]
    fn paired_window_requires_opt_in_and_does_not_change_ordinary_read_limits() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        disk.batch = None;
        assert!(!disk.stream_batch(0, PAIRED_BYTES, &mut || panic!(), &mut |_| panic!()));
        assert!(disk.batch.is_none());
        assert!(disk.prepare_paired_reads());
        let base = disk.batch.as_ref().unwrap().as_ptr();
        assert!(disk.prepare_paired_with(|_, _| panic!("replaced an existing window")));
        assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), base);
        assert!(!disk.read_batch(0, &mut vec![0; PAIRED_BYTES]));
        for (lba, bytes) in [
            (0, BATCH_BYTES + SECTOR_BYTES),
            (0, PAIRED_BYTES - SECTOR_BYTES),
            (0, PAIRED_BYTES - 1),
            (0, PAIRED_BYTES + SECTOR_BYTES),
            (1, PAIRED_BYTES),
            (u32::MAX, PAIRED_BYTES),
        ] {
            assert!(!disk.stream_batch(lba, bytes, &mut || panic!(), &mut |_| panic!()));
        }
        assert_eq!(registers, [0; 32]);
    }

    #[test]
    fn failed_pair_reservation_keeps_a_regular_window_or_the_small_fallback() {
        for regular in [true, false] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            disk.batch = None;
            let mut requests = Vec::new();
            assert!(!disk.prepare_paired_with(|wide, bytes| {
                requests.push(bytes);
                if regular && bytes == BATCH_BYTES {
                    batch_memory(wide, bytes)
                } else {
                    Vec::new()
                }
            }));
            assert_eq!(requests, [PAIRED_BYTES, BATCH_BYTES]);
            assert!(!disk.prepare_paired_with(|_, _| panic!("retried allocation")));
            assert!(!disk.stream_batch(0, PAIRED_BYTES, &mut || panic!(), &mut |_| panic!()));
            let memory = disk.batch.as_ref().unwrap();
            let expected = if regular { BATCH_BYTES } else { 0 };
            assert_eq!(core::mem::size_of_val(memory.as_slice()), expected);
            let base = memory.as_ptr();
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let mut first = 0;
            let result = disk.stream_batch(0, BATCH_BYTES, &mut || {
                // SAFETY: the command table, slot and port are host test data.
                unsafe {
                    let sectors = table.add(3).read_volatile();
                    header.add(1).write_volatile(sectors * SECTOR_BYTES as u32);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                }
            }, &mut |data| {
                first = data.len();
                regular // decline the first small piece to stop before a second DMA
            });
            assert_eq!(result, regular);
            assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), base);
            if regular {
                assert_eq!(first, BATCH_BYTES);
            } else {
                assert!((SECTOR_BYTES..=64 << 10).contains(&first));
            }
        }
    }

    #[test]
    fn paired_command_checks_full_prdbc_and_never_retries_with_a_smaller_window() {
        check_stream_command(PAIRED_BYTES);
    }

    #[test]
    fn quad_command_checks_full_prdbc_and_never_retries_with_a_smaller_window() {
        check_stream_command(QUAD_BYTES);
    }

    #[cfg(feature = "archive-batch")]
    #[test]
    fn unavailable_single_batch_declines_before_dma_and_partial_completion_is_final() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        disk.sectors = 1024;
        disk.batch = Some(Vec::new());
        let mut dst = vec![0x7b; BATCH_BYTES];
        assert_eq!(disk.try_read_one_batch_with(42, &mut dst, &mut || panic!()), None);
        assert_eq!(disk.try_read_one_batch_with(513, &mut dst, &mut || panic!()), Some(false));
        assert_eq!(disk.try_read_one_batch_with(0, &mut dst[1..], &mut || panic!()), Some(false));
        assert_eq!(disk.try_read_one_batch_with(0, &mut dst[..65536], &mut || panic!()), Some(false));
        disk.batch = Some(vec![0x6464; BATCH_BYTES / 2]);
        for (len, transferred, status) in [
            (BATCH_BYTES, BATCH_BYTES - 2, 0),
            (BATCH_BYTES, BATCH_BYTES, 1),
            (BATCH_BYTES, BATCH_BYTES, 0),
            (69632, 69632, 0),
        ] {
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let mut calls = 0;
            dst.fill(0x7b);
            let result = disk.try_read_one_batch_with(42, &mut dst[..len], &mut || {
                calls += 1;
                // SAFETY: only the host test fixture's command and register memory.
                unsafe {
                    assert_eq!(table.add(3).read_volatile(), (len / SECTOR_BYTES) as u32);
                    header.add(1).write_volatile(transferred as u32);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                    port.add(REG_PXTFD_OFF / 4).write_volatile(status);
                }
            });
            let ok = transferred == len && status == 0;
            assert_eq!(calls, 1);
            assert_eq!(result, Some(ok));
            assert!(dst[..len].iter().all(|&b| b == if ok { 0x64 } else { 0x7b }));
            assert!(dst[len..].iter().all(|&b| b == 0x7b));
        }
    }

    #[test]
    fn copied_batch_runs_work_once_and_publishes_only_a_complete_transfer() {
        check_stream_command(BATCH_BYTES);
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        for len in [0, 511, BATCH_BYTES + SECTOR_BYTES] {
            let mut buf = vec![0x9d; len];
            assert_eq!(disk.read_batch_with_work(0, &mut buf, &mut || panic!()), len == 0);
            assert!(buf.iter().all(|b| *b == 0x9d));
        }
    }

    fn check_stream_command(bytes: usize) {
        let sectors = (bytes / SECTOR_BYTES) as u32;
        for (reported, status, accept) in [
            (bytes, 0, true),
            (BATCH_BYTES, 0, true),
            (bytes - 2, 0, true),
            (bytes + 2, 0, true),
            (bytes, 1, true),
            (bytes, 0, false),
        ] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            disk.batch = None;
            disk.sectors = u64::from(sectors);
            if bytes == BATCH_BYTES {
                disk.batch = Some(vec![0x4a4a; BATCH_BYTES / 2]);
            } else if bytes == QUAD_BYTES {
                assert!(disk.prepare_quad_reads());
            } else {
                assert!(disk.prepare_paired_reads());
            }
            let base = disk.batch.as_ref().unwrap().as_ptr().cast::<u8>();
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let mut work = 0;
            let mut complete_dma = || {
                work += 1;
                // SAFETY: the mock register and command memory remain live.
                unsafe {
                    assert_eq!(port.add(REG_PXCI_OFF / 4).read_volatile(), 1);
                    assert_eq!(table.add(3).read_volatile(), sectors);
                    assert_eq!(header.add(1).read_volatile(), 0);
                    header.add(1).write_volatile(reported as u32);
                    port.add(REG_PXTFD_OFF / 4).write_volatile(status);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                }
            };
            let complete = reported == bytes && status == 0;
            if bytes == BATCH_BYTES {
                let mut buf = vec![0x9d; bytes];
                assert_eq!(disk.read_batch_with_work(0, &mut buf, &mut complete_dma), complete);
                let expected = if complete { 0x4a } else { 0x9d };
                assert!(buf.iter().all(|b| *b == expected));
            } else {
                let mut received = 0;
                let result = disk.stream_batch(0, bytes, &mut complete_dma, &mut |data| {
                    received += 1;
                    assert_eq!(data.as_ptr(), base);
                    assert_eq!(data.len(), bytes);
                    accept
                });
                assert_eq!(received, usize::from(complete));
                assert_eq!(result, complete && accept);
            }
            assert_eq!(work, 1);
            assert_eq!(disk.batch.as_ref().unwrap().as_ptr().cast::<u8>(), base);
            // SAFETY: any fallback command would have used a smaller count.
            assert_eq!(unsafe { table.add(3).read_volatile() }, sectors);
        }
    }

    #[test]
    fn quad_opt_in_never_moves_a_window_and_allows_a_pair_after_reservation_failure() {
        for available in [false, true] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            disk.batch = None;
            disk.sectors = (QUAD_BYTES / SECTOR_BYTES) as u64;
            assert!(!disk.stream_batch(0, QUAD_BYTES, &mut || panic!(), &mut |_| panic!()));
            assert_eq!(disk.prepare_quad_with(|wide, size| {
                assert_eq!(size, QUAD_BYTES);
                if available { batch_memory(wide, size) } else { Vec::new() }
            }), available);
            assert!(disk.prepare_paired_reads());
            let base = disk.batch.as_ref().unwrap().as_ptr();
            assert_eq!(disk.prepare_quad_with(|_, _| panic!("moved window")), available);
            assert_eq!(disk.batch.as_ref().unwrap().as_ptr(), base);
            if !available {
                assert!(!disk.stream_batch(0, QUAD_BYTES, &mut || panic!(), &mut |_| panic!()));
            }
            assert!(!disk.read_batch(0, &mut vec![0; QUAD_BYTES]));
            for (at, bytes) in [
                (0, 3 * BATCH_BYTES),
                (0, QUAD_BYTES - SECTOR_BYTES),
                (0, QUAD_BYTES + SECTOR_BYTES),
                (1, QUAD_BYTES),
            ] {
                assert!(!disk.stream_batch(at, bytes, &mut || panic!(), &mut |_| panic!()));
            }
            assert_eq!(registers, [0; 32]);
        }
    }

    #[test]
    fn paired_range_checks_the_last_sector_and_the_final_dma_byte() {
        check_range(PAIRED_BYTES);
        check_range(QUAD_BYTES);
    }

    fn check_range(bytes: usize) {
        let start = u32::MAX - (bytes / SECTOR_BYTES) as u32 + 1;
        assert!(batch_fits(start, bytes, 1 << 32));
        assert!(!batch_fits(start, bytes, u64::from(u32::MAX)));
        assert!(!batch_fits(start + 1, bytes, u64::MAX));
        let last = u32::MAX as usize - (bytes - 1);
        assert!(dma_addressable(last, bytes, false));
        assert!(!dma_addressable(last + 2, bytes, false));
        assert!(dma_addressable(last + 2, BATCH_BYTES, false));
        assert!(!dma_addressable(usize::MAX - 1, bytes, true));
    }

    #[test]
    fn stream_empty_or_invalid_requests_never_issue_a_command() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        for (lba, bytes, ok) in [
            (u32::MAX, 0, true),
            (0, SECTOR_BYTES - 1, false),
            (0, BATCH_BYTES + SECTOR_BYTES, false),
            (1024, SECTOR_BYTES, false),
            (u32::MAX, 2 * SECTOR_BYTES, false),
        ] {
            assert_eq!(
                disk.stream_batch(lba, bytes, &mut || panic!("work"), &mut |_| panic!("data")),
                ok
            );
        }
        assert_eq!(registers, [0; 32]);
    }

    #[test]
    fn split_commands_advance_by_sectors_and_run_work_only_on_the_first() {
        for usable in [SECTOR_BYTES, 33 * SECTOR_BYTES, 64 << 10, BATCH_BYTES] {
            let mut work = 0;
            let mut received = 0;
            let first = u32::MAX - (BATCH_BYTES / SECTOR_BYTES) as u32 + 1;
            assert!(batch_commands(first, BATCH_BYTES, usable, &mut || work += 1, |at, len, run| {
                assert_eq!(at, u64::from(first) + (received / SECTOR_BYTES) as u64);
                assert_eq!(len, (BATCH_BYTES - received).min(usable));
                assert_eq!(run.is_some(), received == 0);
                if let Some(run) = run {
                    run();
                }
                received += len;
                true
            }));
            assert_eq!(work, 1);
            assert_eq!(received, BATCH_BYTES);
        }
    }

    #[test]
    fn stream_lends_the_dma_window_only_after_complete_success() {
        const LEN: usize = 3 * SECTOR_BYTES;
        for (transferred, tfd, ok) in [
            (LEN, 0, true),
            (LEN - SECTOR_BYTES, 0, false),
            (LEN + SECTOR_BYTES, 0, false),
            (LEN, 1, false),
        ] {
            let mut registers = [0; 32];
            let mut disk = memory_disk(&mut registers);
            let port = disk.port_regs;
            let header = disk.cmd_list.cast::<u32>();
            let table = disk.cmd_table.cast::<u32>();
            let base = disk.data_buffer();
            let (offset, usable) = batch_window(base as usize, 64 << 10).unwrap();
            assert!(usable >= LEN);
            // SAFETY: batch_window bounded the span in the mock allocation.
            let data = unsafe { base.add(offset) };
            let mut worked = 0;
            let mut received = 0;
            let result = disk.stream_batch(17, LEN, &mut || {
                worked += 1;
                // SAFETY: simulate the device after the driver issues slot
                // zero. The host allocations remain live until return.
                unsafe {
                    assert_eq!(port.add(REG_PXCI_OFF / 4).read_volatile(), 1);
                    assert_eq!(table.add(1).read_volatile() & 0x00ff_ffff, 17);
                    assert_eq!(table.add(3).read_volatile(), 3);
                    let prd = table.add(0x80 / 4);
                    assert_eq!(prd.read_volatile(), data as u32);
                    assert_eq!(prd.add(1).read_volatile(), ((data as u64) >> 32) as u32);
                    assert_eq!(prd.add(3).read_volatile(), LEN as u32 - 1);
                    assert_eq!(header.add(1).read_volatile(), 0);
                    data.write_bytes(0xa7, LEN);
                    header.add(1).write_volatile(transferred as u32);
                    port.add(REG_PXTFD_OFF / 4).write_volatile(tfd);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                }
            }, &mut |chunk| {
                received += 1;
                assert_eq!(chunk.as_ptr(), data.cast_const());
                assert_eq!(chunk, &[0xa7; LEN]);
                true
            });
            assert_eq!(result, ok);
            assert_eq!(worked, 1);
            assert_eq!(received, usize::from(ok));
        }
    }

    #[test]
    fn declining_a_chunk_stops_before_the_next_dma() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        let port = disk.port_regs;
        let header = disk.cmd_list.cast::<u32>();
        let table = disk.cmd_table.cast::<u32>();
        let mut received = 0;
        assert!(!disk.stream_batch(5, BATCH_BYTES, &mut || {
            // SAFETY: the mock register and command memory remain live.
            unsafe {
                let sectors = table.add(3).read_volatile();
                header.add(1).write_volatile(sectors * SECTOR_BYTES as u32);
                port.add(REG_PXIS_OFF / 4).write_volatile(1);
            }
        }, &mut |chunk| {
            assert!(!chunk.is_empty() && chunk.len() < BATCH_BYTES);
            received += 1;
            false
        }));
        assert_eq!(received, 1);
        // SAFETY: another command would have changed the LBA in the FIS.
        assert_eq!(unsafe { table.add(1).read_volatile() } & 0x00ff_ffff, 5);
    }

    #[test]
    fn auto_provisioning_needs_exact_emulated_model() {
        let mut words = [0u16; 256];
        assert!(!is_qemu_disk(&words[..39]));
        assert!(!is_qemu_disk(&words));
        for (w, bytes) in words[27..47].iter_mut().zip(b"QEMU HARDDISK                           ".chunks_exact(2)) {
            *w = u16::from_be_bytes([bytes[0], bytes[1]]);
        }
        assert!(is_qemu_disk(&words));
        words[46] = 1;
        assert!(!is_qemu_disk(&words));
    }

    #[test]
    fn batch_requests_reject_partial_out_of_bounds_and_wrapped_ranges() {
        assert!(batch_fits(u32::MAX, 0, 0));
        assert!(batch_fits(1, BATCH_BYTES, 513));
        assert!(!batch_fits(1, BATCH_BYTES, 512));
        assert!(!batch_fits(0, BATCH_BYTES + SECTOR_BYTES, u64::MAX));
        assert!(!batch_fits(0, BATCH_BYTES - 1, u64::MAX));
        assert!(batch_fits(u32::MAX, SECTOR_BYTES, 1 << 32));
        assert!(!batch_fits(u32::MAX, 2 * SECTOR_BYTES, u64::MAX));
    }

    #[test]
    fn fallback_still_uses_one_bounded_prd_under_memory_pressure() {
        assert_eq!(AhciDisk::READ_SECTORS, 128);
        let normal = AhciDisk::READ_SECTORS * SECTOR_BYTES;
        assert_eq!(batch_window(1, normal), None);
        assert_eq!(batch_window(usize::MAX - 1, normal), None);
        assert_eq!(batch_window(0, BATCH_BYTES + SECTOR_BYTES), None);
        assert_eq!(batch_window(PRD_BYTES - 256, SECTOR_BYTES), None);
        assert_eq!(batch_window(0, SECTOR_BYTES - 1), None);
        assert_eq!(batch_window(0, normal), Some((0, normal)));
        for gap in (0..=normal).step_by(2) {
            let base = PRD_BYTES - gap;
            let (offset, n) = batch_window(base, normal).unwrap();
            let addr = base + offset;
            assert!(offset + n <= normal);
            assert!(n >= normal / 2 && n.is_multiple_of(SECTOR_BYTES));
            assert_eq!(first_prd_bytes(addr, n), n);
            assert_eq!(addr / PRD_BYTES, (addr + n - 1) / PRD_BYTES);
            assert!(BATCH_BYTES.div_ceil(n) <= 2 * BATCH_BYTES / normal);
        }
    }

    #[test]
    fn optional_window_is_reused_and_only_full_transfers_are_delivered() {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        disk.batch = None;
        let port = disk.port_regs;
        let header = disk.cmd_list.cast::<u32>();
        let mut window = None;
        for transferred in [BATCH_BYTES, BATCH_BYTES, BATCH_BYTES - 2] {
            let mut received = 0;
            let result = disk.stream_batch(7, BATCH_BYTES, &mut || {
                // SAFETY: simulate the total byte count reported for slot 0.
                unsafe {
                    header.add(1).write_volatile(transferred as u32);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                }
            }, &mut |chunk| {
                assert_eq!(chunk.len(), BATCH_BYTES);
                received += 1;
                true
            });
            let memory = disk.batch.as_ref().unwrap();
            assert_eq!(memory.len() * core::mem::size_of::<u16>(), BATCH_BYTES);
            assert_eq!(*window.get_or_insert(memory.as_ptr()), memory.as_ptr());
            assert_eq!(result, transferred == BATCH_BYTES);
            assert_eq!(received, usize::from(result));
        }
    }

    #[test]
    fn every_word_aligned_batch_keeps_the_full_window_for_one_command() {
        check_window(BATCH_BYTES);
        check_window(PAIRED_BYTES);
        check_window(QUAD_BYTES);
    }

    fn check_window(capacity: usize) {
        assert_eq!(batch_window(1, capacity), None);
        assert_eq!(batch_window(usize::MAX - 1, capacity), None);
        for gap in (0..=capacity + 2).step_by(2) {
            let base = PRD_BYTES - gap;
            assert_eq!(batch_window(base, capacity), Some((0, capacity)));
            for bytes in [capacity, capacity - SECTOR_BYTES] {
                let first = first_prd_bytes(base, bytes);
                assert!(first > 0 && first <= bytes && first.is_multiple_of(2));
                assert_eq!(base / PRD_BYTES, (base + first - 1) / PRD_BYTES);
                if first < bytes {
                    assert_eq!(base + first, PRD_BYTES);
                    assert!((bytes - first).is_multiple_of(2));
                    assert_eq!((base + first) / PRD_BYTES, (base + bytes - 1) / PRD_BYTES);
                }
            }
        }
    }

    #[test]
    fn one_command_encodes_both_prds_and_clears_the_second_on_reuse() {
        check_command_prds(BATCH_BYTES);
        check_command_prds(PAIRED_BYTES);
        check_command_prds(QUAD_BYTES);
    }

    fn check_command_prds(bytes: usize) {
        let mut registers = [0; 32];
        let mut disk = memory_disk(&mut registers);
        let port = disk.port_regs;
        let table = disk.cmd_table.cast::<u32>();
        let header = disk.cmd_list.cast::<u32>();
        // Force a boundary at a known offset in a host allocation.
        let mut memory = vec![0u16; (PRD_BYTES + 2 * bytes) / 2];
        let base = memory.as_mut_ptr().cast::<u8>();
        let boundary = (base as usize + bytes).next_multiple_of(PRD_BYTES);
        for gap in [2, bytes - 2, bytes, 256, 0] {
            let entries: u32 = if gap == 0 || gap == bytes { 1 } else { 2 };
            let first = if entries == 1 { bytes } else { gap };
            let count = (bytes / SECTOR_BYTES) as u16;
            // SAFETY: the aligned boundary has enough live storage
            // on each side. The mock port never performs a real transfer.
            unsafe {
                let data = base.add(boundary - base as usize - gap);
                let mut complete = || {
                    assert_eq!(header.read_volatile(), 5 | (entries << 16));
                    assert_eq!(table.add(3).read_volatile(), u32::from(count));
                    let prd = table.add(0x80 / 4);
                    assert_eq!(prd.read_volatile(), data as u32);
                    assert_eq!(prd.add(1).read_volatile(), (data as u64 >> 32) as u32);
                    assert_eq!(prd.add(3).read_volatile(), first as u32 - 1);
                    if entries == 2 {
                        assert_eq!(prd.add(4).read_volatile(), boundary as u32);
                        assert_eq!(prd.add(5).read_volatile(), (boundary as u64 >> 32) as u32);
                        assert_eq!(prd.add(6).read_volatile(), 0);
                        assert_eq!(prd.add(7).read_volatile(), (bytes - first) as u32 - 1);
                    } else {
                        assert!((4..8).all(|i| prd.add(i).read_volatile() == 0));
                    }
                    header.add(1).write_volatile(bytes as u32);
                    port.add(REG_PXIS_OFF / 4).write_volatile(1);
                };
                assert!(disk.execute_with_work(CMD_READ_DMA_EXT, 7, count, data, Some(&mut complete)));
            }
        }
    }

    #[test]
    fn maximum_transfer_fits_for_every_base_alignment() {
        for base in 0..DMA_ALIGNMENT {
            let start = aligned_dma_offset(base);
            assert_eq!((base + start) % DMA_ALIGNMENT, 0);
            assert_eq!((base + start + FIS_OFFSET) % 256, 0);
            assert_eq!((base + start + TABLE_OFFSET) % 128, 0);
            assert!(start + DATA_OFFSET + MAX_SECTORS as usize * SECTOR_BYTES <= DMA_BYTES);
        }
    }
}
