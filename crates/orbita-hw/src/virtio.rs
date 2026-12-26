//! Транспорт virtio 1.x поверх PCI (modern) и split-virtqueue.
//!
//! Используется драйверами `virtio-gpu` (рендер на реальной видеокарте
//! хоста через virgl), `virtio-net` (Ethernet) и `virtio-input` (абсолютный указатель).
//!
//! ```text
//!  PCI config space ──► vendor capabilities (cfg_type 1..4)
//!        │                 COMMON  — фичи, статус, настройка очередей
//!        │                 NOTIFY  — «дверной звонок» очереди
//!        │                 ISR     — причина прерывания
//!        │                 DEVICE  — конфигурация конкретного устройства
//!        ▼
//!   VirtioPci::probe → negotiate(features) → setup_queue(i) → DRIVER_OK
//!                                              │
//!                                  Virtqueue: desc[] / avail / used
//! ```
//!
//! Ядро отображает память тождественно (физический адрес = виртуальный),
//! поэтому адрес буфера в куче сразу годится для DMA.

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use crate::pci::{PciAddress, PciBarKind, PciDevice, enable_bus_master, read_config_u8, read_config_u32};

/// Бит `VIRTIO_F_VERSION_1` — обязательный для modern-устройств.
pub const VIRTIO_F_VERSION_1: u64 = 1 << 32;

const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;
const STATUS_FAILED: u8 = 128;

const CAP_COMMON: u8 = 1;
const CAP_NOTIFY: u8 = 2;
const CAP_ISR: u8 = 3;
const CAP_DEVICE: u8 = 4;
const CAP_SHARED_MEMORY: u8 = 8;

// Смещения в `struct virtio_pci_common_cfg`.
const C_DFSELECT: usize = 0x00;
const C_DF: usize = 0x04;
const C_GFSELECT: usize = 0x08;
const C_GF: usize = 0x0C;
const C_NUM_QUEUES: usize = 0x12;
const C_STATUS: usize = 0x14;
const C_Q_SELECT: usize = 0x16;
const C_Q_SIZE: usize = 0x18;
const C_Q_MSIX: usize = 0x1A;
const C_Q_ENABLE: usize = 0x1C;
const C_Q_NOFF: usize = 0x1E;
const C_Q_DESC: usize = 0x20;
const C_Q_DRIVER: usize = 0x28;
const C_Q_DEVICE: usize = 0x30;

/// Ошибки транспорта.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VirtioError {
    /// Нет нужной vendor-capability или BAR.
    NoCapability,
    /// Устройство не приняло набор фич.
    FeaturesRejected,
    /// Очередь недоступна (размер 0).
    QueueUnavailable,
    /// В очереди нет свободных дескрипторов.
    QueueFull,
    /// Устройство не ответило за отведённое время.
    Timeout,
}

/// Подключение к virtio-устройству через PCI.
pub struct VirtioPci {
    /// Адрес устройства на шине.
    pub address: PciAddress,
    common: *mut u8,
    notify: *mut u8,
    notify_mult: u32,
    notify_len: u32,
    isr: *mut u8,
    device: *mut u8,
    device_len: u32,
    pub(crate) shared: Option<SharedRegion>,
}

// Устройство используется из одного потока ядра.
unsafe impl Send for VirtioPci {}

fn bar_base(dev: &PciDevice, bar: u8) -> Option<u64> {
    let b = dev.bars.get(bar as usize).copied().flatten()?;
    if b.kind == PciBarKind::IoPort || b.base == 0 {
        return None;
    }
    Some(b.base)
}

/// Device-published shared-memory region. Access is allowed only after a
/// successful map request and a separate check of the CPU page tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SharedRegion {
    pub id: u8,
    pub start: u64,
    pub size: u64,
}

fn shared_region(id: u8, base: u64, bar_size: u64, parts: [u32; 4]) -> Option<SharedRegion> {
    let [lo, size, high, size_high] = parts;
    let offset = u64::from(lo) | (u64::from(high) << 32);
    let size = u64::from(size) | (u64::from(size_high) << 32);
    let end = offset.checked_add(size)?;
    if size == 0 || base == 0 || (bar_size != 0 && end > bar_size) {
        return None;
    }
    base.checked_add(end)?;
    Some(SharedRegion {
        id,
        start: base + offset,
        size,
    })
}

impl VirtioPci {
    /// Находит регионы конфигурации по vendor-capabilities устройства.
    ///
    /// Принимает: PCI-устройство (modern virtio).
    /// Возвращает: транспорт или [`VirtioError::NoCapability`].
    pub fn probe(dev: &PciDevice) -> Result<VirtioPci, VirtioError> {
        let regions = Self::regions(dev)?;
        enable_bus_master(dev.address);
        Ok(regions)
    }

    /// Inspect shared memory without enabling DMA or touching device registers.
    pub(crate) fn shared_region(dev: &PciDevice) -> Option<SharedRegion> {
        Self::regions(dev).ok()?.shared
    }

    /// Locate modern capabilities without enabling bus mastering. Boot-time
    /// devices may need to reset firmware queues before permitting DMA.
    pub(crate) fn regions(dev: &PciDevice) -> Result<VirtioPci, VirtioError> {
        let a = dev.address;
        let mut common = None;
        let mut notify = None;
        let mut notify_mult = 0;
        let mut notify_len = 0;
        let mut isr = None;
        let mut device = None;
        let mut device_len = 0;
        let mut shared = None;
        // Обходим список capabilities сами: их может быть больше, чем
        // запоминает инвентаризация PCI.
        let mut off = read_config_u8(a, 0x34) & !3;
        let mut guard = 0;
        while off >= 0x40 && guard < 48 {
            guard += 1;
            let id = read_config_u8(a, off);
            let next = read_config_u8(a, off + 1) & !3;
            let length = read_config_u8(a, off + 2);
            if id == 0x09 && off <= 0xf0 && length >= 16 && u16::from(off) + u16::from(length) <= 256 {
                let cfg_type = read_config_u8(a, off + 3);
                let bar = read_config_u8(a, off + 4);
                let offset = read_config_u32(a, off + 8) as u64;
                let len = read_config_u32(a, off + 12);
                if let Some(start) = bar_base(dev, bar)
                    .and_then(|base| base.checked_add(offset))
                    .filter(|addr| addr.checked_add(u64::from(len)).is_some() && (len > 0 || cfg_type == CAP_SHARED_MEMORY))
                {
                    let ptr = start as *mut u8;
                    match cfg_type {
                        CAP_COMMON if common.is_none() && start % 4 == 0 && len >= 56 => common = Some(ptr),
                        CAP_NOTIFY if notify.is_none() && off <= 0xec
                            && length >= 20 && start % 2 == 0 && len >= 2 => {
                            notify = Some(ptr);
                            notify_len = len;
                            notify_mult = read_config_u32(a, off + 16);
                        }
                        CAP_ISR if isr.is_none() => isr = Some(ptr),
                        CAP_SHARED_MEMORY if length >= 24 && shared.is_none() => {
                            let id = read_config_u8(a, off + 5);
                            if id == 1 {
                                shared = shared_region(
                                    id,
                                    start - offset,
                                    dev.bars[bar as usize].map_or(0, |b| b.size),
                                    [
                                        offset as u32,
                                        read_config_u32(a, off + 12),
                                        read_config_u32(a, off + 16),
                                        read_config_u32(a, off + 20),
                                    ],
                                );
                            }
                        }
                        CAP_DEVICE if device.is_none() => {
                            device_len = read_config_u32(a, off + 12);
                            device = Some(ptr);
                        }
                        _ => {}
                    }
                }
            }
            if next == 0 {
                break;
            }
            off = next;
        }
        let (Some(common), Some(notify), Some(isr)) = (common, notify, isr) else {
            return Err(VirtioError::NoCapability);
        };
        Ok(VirtioPci {
            address: a,
            common,
            notify,
            notify_mult,
            notify_len,
            isr,
            device: device.unwrap_or(core::ptr::null_mut()),
            device_len,
            shared,
        })
    }

    fn r8(&self, off: usize) -> u8 {
        unsafe { read_volatile(self.common.add(off)) }
    }
    fn w8(&self, off: usize, v: u8) {
        unsafe { write_volatile(self.common.add(off), v) }
    }
    fn r16(&self, off: usize) -> u16 {
        unsafe { read_volatile(self.common.add(off) as *const u16) }
    }
    fn w16(&self, off: usize, v: u16) {
        unsafe { write_volatile(self.common.add(off) as *mut u16, v) }
    }
    fn r32(&self, off: usize) -> u32 {
        unsafe { read_volatile(self.common.add(off) as *const u32) }
    }
    fn w32(&self, off: usize, v: u32) {
        unsafe { write_volatile(self.common.add(off) as *mut u32, v) }
    }
    fn w64(&self, off: usize, v: u64) {
        self.w32(off, v as u32);
        self.w32(off + 4, (v >> 32) as u32);
    }

    /// A zero readback is the device acknowledgement that DMA has stopped.
    pub(crate) fn reset(&mut self) -> Result<(), VirtioError> {
        self.w8(C_STATUS, 0);
        let mut spins = 0;
        while self.r8(C_STATUS) != 0 && spins < 1_000_000 {
            spins += 1;
            for _ in 0..200 {
                core::hint::spin_loop(); // не душим QEMU опросом MMIO
            }
        }
        if self.r8(C_STATUS) != 0 { return Err(VirtioError::Timeout); }
        Ok(())
    }

    /// Сбрасывает устройство и согласует фичи.
    ///
    /// Принимает: желаемые фичи (`VIRTIO_F_VERSION_1` добавляется сам).
    /// Возвращает: фичи, которые приняты обеими сторонами.
    pub fn negotiate(&mut self, wanted: u64) -> Result<u64, VirtioError> {
        self.negotiate_with_offer(wanted).map(|(_, accepted)| accepted)
    }

    /// Performs the same negotiation as [Self::negotiate], returning the
    /// offered and accepted feature words separately for device diagnostics.
    pub(crate) fn negotiate_with_offer(&mut self, wanted: u64) -> Result<(u64, u64), VirtioError> {
        self.reset()?;
        self.w8(C_STATUS, STATUS_ACKNOWLEDGE);
        self.w8(C_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
        self.w32(C_DFSELECT, 0);
        let lo = self.r32(C_DF) as u64;
        self.w32(C_DFSELECT, 1);
        let hi = self.r32(C_DF) as u64;
        let offered = lo | (hi << 32);
        let accepted = offered & (wanted | VIRTIO_F_VERSION_1);
        self.w32(C_GFSELECT, 0);
        self.w32(C_GF, accepted as u32);
        self.w32(C_GFSELECT, 1);
        self.w32(C_GF, (accepted >> 32) as u32);
        self.w8(C_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK);
        if self.r8(C_STATUS) & STATUS_FEATURES_OK == 0 {
            self.w8(C_STATUS, STATUS_FAILED);
            return Err(VirtioError::FeaturesRejected);
        }
        Ok((offered, accepted))
    }

    /// Число очередей устройства.
    pub fn num_queues(&self) -> u16 {
        self.r16(C_NUM_QUEUES)
    }

    /// Создаёт и включает очередь `index` (размер — не больше `max_size`).
    pub fn setup_queue(&mut self, index: u16, max_size: u16) -> Result<Virtqueue, VirtioError> {
        self.w16(C_Q_SELECT, index);
        let dev_size = self.r16(C_Q_SIZE);
        if dev_size == 0 {
            return Err(VirtioError::QueueUnavailable);
        }
        let size = dev_size.min(max_size).max(1);
        self.w16(C_Q_SIZE, size);
        self.w16(C_Q_MSIX, 0xFFFF); // без прерываний: опрос used-кольца
        let q = Virtqueue::new(index, size);
        self.w64(C_Q_DESC, q.desc_addr());
        self.w64(C_Q_DRIVER, q.avail_addr());
        self.w64(C_Q_DEVICE, q.used_addr());
        let noff = self.r16(C_Q_NOFF) as usize;
        let offset = noff * self.notify_mult as usize;
        if offset % 2 != 0 || offset + 2 > self.notify_len as usize {
            return Err(VirtioError::NoCapability);
        }
        let mut q = q;
        q.notify = unsafe { self.notify.add(offset) } as *mut u16;
        self.w16(C_Q_ENABLE, 1);
        Ok(q)
    }

    /// Сообщает устройству, что драйвер готов.
    pub fn driver_ok(&mut self) {
        let s = self.r8(C_STATUS);
        self.w8(C_STATUS, s | STATUS_DRIVER_OK);
    }

    /// Drivers may consume a result only in the negotiated, running state.
    pub(crate) fn operational(&self) -> bool {
        const NEEDS_RESET: u8 = 64;
        let ready = STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK;
        self.r8(C_STATUS) & (ready | STATUS_FAILED | NEEDS_RESET) == ready
    }

    /// Reads a consistent prefix of the device-specific configuration.
    pub(crate) fn config_prefix<const N: usize>(&self) -> Option<[u8; N]> {
        if self.device.is_null() || N > self.device_len as usize {
            return None;
        }
        for _ in 0..8 {
            let generation = self.r8(0x15);
            let bytes = core::array::from_fn(|i| self.device_cfg_u8(i));
            if generation == self.r8(0x15) {
                return Some(bytes);
            }
        }
        None
    }

    /// Читает 32-битное поле конфигурации устройства.
    pub fn device_cfg_u32(&self, off: usize) -> u32 {
        if self.device.is_null() {
            return 0;
        }
        unsafe { read_volatile(self.device.add(off) as *const u32) }
    }

    /// Reads four aligned bytes at `offset` only within the declared
    /// device configuration region, or returns `None`.
    pub(crate) fn checked_device_cfg_u32(&self, offset: u32) -> Option<u32> {
        let end = offset.checked_add(4)?;
        if self.device.is_null() || end > self.device_len
            || !(self.device as usize).wrapping_add(offset as usize).is_multiple_of(4) {
            return None;
        }
        let value = unsafe { read_volatile(self.device.add(offset as usize) as *const u32) };
        Some(u32::from_le(value))
    }

    /// Пишет 32-битное поле конфигурации устройства.
    pub fn set_device_cfg_u32(&self, off: usize, v: u32) {
        if !self.device.is_null() {
            unsafe { write_volatile(self.device.add(off) as *mut u32, v) }
        }
    }

    /// Пишет байт конфигурации устройства.
    pub fn set_device_cfg_u8(&self, off: usize, v: u8) {
        if !self.device.is_null() && off < self.device_len as usize {
            unsafe { write_volatile(self.device.add(off), v) }
        }
    }

    /// Читает байт конфигурации устройства.
    pub fn device_cfg_u8(&self, off: usize) -> u8 {
        if self.device.is_null() || off >= self.device_len as usize {
            return 0;
        }
        unsafe { read_volatile(self.device.add(off)) }
    }

    /// Сбрасывает флаг прерывания (чтение ISR).
    pub fn ack_isr(&self) -> u8 {
        unsafe { read_volatile(self.isr) }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Desc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

const DESC_F_NEXT: u16 = 1;
const DESC_F_WRITE: u16 = 2;

/// Split-virtqueue: таблица дескрипторов, кольцо avail (драйвер → устройство)
/// и кольцо used (устройство → драйвер).
pub struct Virtqueue {
    /// Номер очереди.
    pub index: u16,
    size: u16,
    storage: Vec<u8>,
    desc_off: usize,
    avail_off: usize,
    used_off: usize,
    free: Vec<u16>,
    last_used: u16,
    avail_idx: u16,
    notify: *mut u16,
    in_flight: usize,
    timed_out: bool,
}

unsafe impl Send for Virtqueue {}

impl Virtqueue {
    fn new(index: u16, size: u16) -> Virtqueue {
        let n = size as usize;
        let desc_bytes = 16 * n;
        let avail_bytes = 6 + 2 * n;
        let used_bytes = 6 + 8 * n;
        // Выравнивание: desc 16, avail 2, used 4 — кладём всё с запасом по 4096.
        let total = desc_bytes + avail_bytes + used_bytes + 3 * 4096;
        let storage = vec![0u8; total];
        let base = storage.as_ptr() as usize;
        let desc_off = ((base + 4095) & !4095) - base;
        let avail_off = desc_off + ((desc_bytes + 15) & !15);
        let used_off = ((base + avail_off + avail_bytes + 4095) & !4095) - base;
        Virtqueue {
            index,
            size,
            storage,
            desc_off,
            avail_off,
            used_off,
            free: (0..size).rev().collect(),
            last_used: 0,
            avail_idx: 0,
            notify: core::ptr::null_mut(),
            in_flight: 0,
            timed_out: false,
        }
    }

    fn base(&self) -> *mut u8 {
        self.storage.as_ptr() as *mut u8
    }
    fn desc_addr(&self) -> u64 {
        self.base() as u64 + self.desc_off as u64
    }
    fn avail_addr(&self) -> u64 {
        self.base() as u64 + self.avail_off as u64
    }
    fn used_addr(&self) -> u64 {
        self.base() as u64 + self.used_off as u64
    }
    fn desc(&self, i: u16) -> *mut Desc {
        unsafe { (self.base().add(self.desc_off) as *mut Desc).add(i as usize) }
    }

    /// Размер очереди (дескрипторов).
    pub fn size(&self) -> u16 {
        self.size
    }

    /// Свободных дескрипторов.
    pub fn free_count(&self) -> usize {
        self.free.len()
    }

    /// Ставит в очередь цепочку буферов: сначала читаемые устройством
    /// (`out`), затем записываемые (`inp`). Не ждёт завершения.
    ///
    /// Буферы должны жить до [`Virtqueue::wait_all`]/[`Virtqueue::collect`].
    pub fn push(&mut self, out: &[(u64, u32)], inp: &[(u64, u32)]) -> Result<u16, VirtioError> {
        if self.timed_out { return Err(VirtioError::Timeout); }
        let n = out.len() + inp.len();
        if n == 0 || self.free.len() < n {
            return Err(VirtioError::QueueFull);
        }
        // Borrow the tail of the free list instead of allocating an ID
        // vector on every packet. Preserve the previous LIFO ordering.
        let free = self.free.len();
        let head = self.free[free - 1];
        for (k, (addr, len)) in out.iter().chain(inp.iter()).enumerate() {
            let write = k >= out.len();
            let mut flags = if write { DESC_F_WRITE } else { 0 };
            let next = if k + 1 < n {
                flags |= DESC_F_NEXT;
                self.free[free - 2 - k]
            } else {
                0
            };
            unsafe { write_volatile(self.desc(self.free[free - 1 - k]), Desc { addr: *addr, len: *len, flags, next }) };
        }
        self.free.truncate(free - n);
        unsafe {
            let ring = self.base().add(self.avail_off + 4) as *mut u16;
            write_volatile(ring.add((self.avail_idx % self.size) as usize), head);
            fence(Ordering::SeqCst);
            self.avail_idx = self.avail_idx.wrapping_add(1);
            write_volatile(self.base().add(self.avail_off + 2) as *mut u16, self.avail_idx);
        }
        self.in_flight += 1;
        Ok(head)
    }

    /// Next descriptor to be assigned by a single-buffer push.
    pub(crate) fn next_free(&self) -> Option<u16> {
        self.free.last().copied()
    }

    /// Hint that the driver polls this queue and needs no completion IRQ.
    pub(crate) fn suppress_interrupts(&self) {
        unsafe { write_volatile(self.avail_addr() as *mut u16, 1) };
    }

    /// Collect a completed single-buffer request only when its full-width
    /// descriptor ID is valid and still belongs to the device.
    pub(crate) fn pop_single(&mut self, pending: &mut [bool]) -> Option<(u16, u32)> {
        let used = unsafe { read_volatile(self.base().add(self.used_off + 2).cast::<u16>()) };
        let count = used.wrapping_sub(self.last_used) as usize;
        if count == 0 || count > self.in_flight {
            return None;
        }
        fence(Ordering::Acquire);
        let pos = (self.last_used % self.size) as usize;
        let entry = unsafe { self.base().add(self.used_off + 4 + pos * 8).cast::<u32>() };
        let head = unsafe { read_volatile(entry) } as usize;
        let len = unsafe { read_volatile(entry.add(1)) };
        if head >= self.size as usize || !*pending.get(head)? {
            return None;
        }
        pending[head] = false;
        self.free.push(head as u16);
        self.last_used = self.last_used.wrapping_add(1);
        self.in_flight -= 1;
        Some((head as u16, len))
    }

    #[cfg(test)]
    pub(crate) fn test_ring(size: u16) -> Self {
        Self::new(0, size)
    }

    #[cfg(test)]
    pub(crate) fn test_complete(&mut self, id: u32, len: u32) {
        unsafe {
            let index = self.base().add(self.used_off + 2).cast::<u16>();
            let used = read_volatile(index);
            let pos = (used % self.size) as usize;
            let entry = self.base().add(self.used_off + 4 + pos * 8).cast::<u32>();
            write_volatile(entry, id);
            write_volatile(entry.add(1), len);
            write_volatile(index, used.wrapping_add(1));
        }
    }

    /// «Звонок» устройству: в очереди есть новые цепочки.
    pub fn kick(&self) {
        fence(Ordering::SeqCst);
        if !self.timed_out && !self.notify.is_null() {
            unsafe { write_volatile(self.notify, self.index) };
        }
    }

    /// Забирает завершённые цепочки; возвращает их число.
    pub fn collect(&mut self) -> usize {
        let mut done = 0;
        loop {
            fence(Ordering::SeqCst);
            let used_idx = unsafe { read_volatile(self.base().add(self.used_off + 2) as *const u16) };
            if used_idx == self.last_used {
                break;
            }
            let slot = (self.last_used % self.size) as usize;
            let elem = unsafe { self.base().add(self.used_off + 4 + slot * 8) as *const u32 };
            let mut id = unsafe { read_volatile(elem) } as u16;
            // Возвращаем все дескрипторы цепочки в свободный список.
            loop {
                let d = unsafe { read_volatile(self.desc(id)) };
                self.free.push(id);
                if d.flags & DESC_F_NEXT == 0 {
                    break;
                }
                id = d.next;
            }
            self.last_used = self.last_used.wrapping_add(1);
            self.in_flight = self.in_flight.saturating_sub(1);
            done += 1;
        }
        done
    }

    /// Забирает одну завершённую цепочку: (головной дескриптор, записано байт).
    pub fn pop_used(&mut self) -> Option<(u16, u32)> {
        fence(Ordering::SeqCst);
        let used_idx = unsafe { read_volatile(self.base().add(self.used_off + 2) as *const u16) };
        if used_idx == self.last_used {
            return None;
        }
        let slot = (self.last_used % self.size) as usize;
        let elem = unsafe { self.base().add(self.used_off + 4 + slot * 8) as *const u32 };
        let head = unsafe { read_volatile(elem) } as u16;
        let len = unsafe { read_volatile(elem.add(1)) };
        let mut id = head;
        loop {
            let d = unsafe { read_volatile(self.desc(id)) };
            self.free.push(id);
            if d.flags & DESC_F_NEXT == 0 {
                break;
            }
            id = d.next;
        }
        self.last_used = self.last_used.wrapping_add(1);
        self.in_flight = self.in_flight.saturating_sub(1);
        Some((head, len))
    }

    /// Ждёт завершения всех цепочек в полёте.
    pub fn wait_all(&mut self) -> Result<(), VirtioError> {
        self.wait_while(|| true)
    }

    /// A timed-out ring cannot be reused, even after a late completion.
    pub(crate) fn timed_out(&self) -> bool {
        self.timed_out
    }

    /// Timeout does not return descriptor ownership to the driver.
    pub(crate) fn wait_while(&mut self, mut waiting: impl FnMut() -> bool) -> Result<(), VirtioError> {
        if self.timed_out { return Err(VirtioError::Timeout); }
        let mut spins: u64 = 0;
        while self.in_flight > 0 {
            if self.collect() == 0 {
                spins += 1;
                if spins > 4_000_000_000 || (spins & 1023 == 0 && !waiting()) {
                    self.timed_out = true;
                    return Err(VirtioError::Timeout);
                }
                core::hint::spin_loop();
            }
        }
        Ok(())
    }

    /// Цепочек в полёте.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Синхронный запрос: один читаемый и один записываемый буфер.
    pub fn request(&mut self, req: &[u8], resp: &mut [u8]) -> Result<(), VirtioError> {
        self.push(&[(req.as_ptr() as u64, req.len() as u32)], &[(resp.as_mut_ptr() as u64, resp.len() as u32)])?;
        self.kick();
        self.wait_all()
    }
}

#[cfg(test)]
mod device_config_tests {
    use super::*;

    #[test]
    fn optional_config_word_must_be_aligned_and_inside_capability() {
        let mut words = [1u32.to_le(), 2u32.to_le(), 3u32.to_le(), 4u32.to_le()];
        let mut pci = VirtioPci {
            address: PciAddress { segment: 0, bus: 0, device: 0, function: 0 },
            common: core::ptr::null_mut(),
            notify: core::ptr::null_mut(),
            notify_mult: 0,
            notify_len: 0,
            isr: core::ptr::null_mut(),
            device: words.as_mut_ptr().cast(),
            device_len: 16,
            shared: None,
        };
        assert_eq!(pci.checked_device_cfg_u32(12), Some(4));
        assert_eq!(pci.checked_device_cfg_u32(1), None, "unaligned read rejected");
        assert_eq!(pci.checked_device_cfg_u32(u32::MAX), None, "overflow rejected");
        assert_eq!(pci.device_cfg_u8(12), 4);
        assert_eq!(pci.device_cfg_u8(16), 0);
        pci.set_device_cfg_u8(16, 9);
        pci.device_len = 15;
        assert_eq!(pci.checked_device_cfg_u32(12), None, "short cap rejected");
        pci.device = core::ptr::null_mut();
        assert_eq!(pci.checked_device_cfg_u32(0), None, "missing cap rejected");
    }
}

#[test]
fn shared_capability_keeps_high_words_and_checks_endpoints() {
    assert_eq!(
        shared_region(1, 0x1000, 0, [0, 8192, 3, 1]),
        Some(SharedRegion {
            id: 1,
            start: 0x300001000,
            size: 0x100002000
        })
    );
    assert!(shared_region(1, 0, 8, [0, 8, 0, 0]).is_none());
    assert!(shared_region(1, 8192, 4096, [64, 4096, 0, 0]).is_none());
    assert!(shared_region(1, 8192, 0, [0, 0, 0, 0]).is_none());
    assert!(shared_region(1, u64::MAX - 15, 0, [4, 12, 0, 0]).is_none());
}

#[test]
fn wait_deadline_keeps_descriptor_ownership_with_device() {
    let mut queue = Virtqueue::new(0, 4);
    assert_eq!(queue.wait_while(|| false), Ok(()));
    queue.push(&[(4096, 64)], &[(8192, 24)]).unwrap();
    let mut checks = 0;
    assert_eq!(
        queue.wait_while(|| {
            checks += 1;
            false
        }),
        Err(VirtioError::Timeout)
    );
    assert_eq!(checks, 1);
    assert_eq!(queue.in_flight(), 1);
    assert_eq!(queue.free_count(), 2);
    assert!(queue.timed_out());
    assert_eq!(queue.wait_all(), Err(VirtioError::Timeout));
    let mut doorbell = 0xbeef;
    queue.notify = &mut doorbell;
    queue.kick();
    assert_eq!(doorbell, 0xbeef);
    assert_eq!(queue.push(&[(100, 32)], &[]), Err(VirtioError::Timeout));
    assert_eq!(queue.free_count(), 2);
}

#[test]
fn device_reset_requires_status_zero_before_releasing_storage() {
    let mut registers = [0xffu8; 64];
    let mut pci = VirtioPci {
        address: PciAddress { segment: 0, bus: 0, device: 0, function: 0 },
        common: registers.as_mut_ptr(),
        notify: core::ptr::null_mut(),
        notify_mult: 0,
        notify_len: 0,
        isr: core::ptr::null_mut(),
        device: core::ptr::null_mut(),
        device_len: 0,
        shared: None,
    };
    pci.reset().unwrap();
    assert_eq!(registers[C_STATUS], 0);
    assert_eq!(registers.iter().filter(|v| **v != 0xff).count(), 1);
}
