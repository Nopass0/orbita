//! Драйвер `virtio-gpu` (QEMU `virtio-vga-gl`): вывод изображения и
//! 3D-ускорение через протокол virgl.
//!
//! В режиме virgl гость не рисует пиксели сам: он создаёт 3D-ресурсы
//! (текстуры, буферы) и отправляет поток команд Gallium (`SUBMIT_3D`) с
//! шейдерами TGSI. QEMU передаёт их в virglrenderer, который исполняет их
//! через OpenGL хоста (аппаратный или программный драйвер). Готовая текстура-цель
//! назначается scanout'ом и показывается окном QEMU (`-display sdl,gl=on`).
//!
//! ```mermaid
//! sequenceDiagram
//!     participant K as Ядро Orbita
//!     participant Q as QEMU virtio-gpu
//!     participant V as virglrenderer
//!     participant G as OpenGL хоста
//!     K->>Q: CTX_CREATE, RESOURCE_CREATE_3D, ATTACH_BACKING
//!     K->>Q: TRANSFER_TO_HOST_3D (вершины, атласы)
//!     K->>Q: SUBMIT_3D (шейдеры, draw_vbo)
//!     Q->>V: vrend_decode
//!     V->>G: OpenGL draw
//!     K->>Q: RESOURCE_FLUSH (scanout)
//!     Q->>G: показать текстуру в окне
//! ```

extern crate alloc;

mod outputs;
pub use outputs::Scanout;
pub mod venus;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::pci::PciDevice;
use crate::virtio::{VirtioError, VirtioPci, Virtqueue};
mod queue;
#[cfg(feature = "virgl-readback-smoke")]
mod readback;
#[cfg(feature = "virgl-readback-smoke")]
pub use readback::{FixturePixels, FixtureScene};

/// Фича: устройство поддерживает 3D (virgl).
pub const VIRTIO_GPU_F_VIRGL: u64 = 1 << 0;
/// Фича: устройство отдаёт EDID.
pub const VIRTIO_GPU_F_EDID: u64 = 1 << 1;

const VIRTIO_GPU_F_RESOURCE_BLOB: u64 = 1 << 3;
const VIRTIO_GPU_F_CONTEXT_INIT: u64 = 1 << 4;
const VIRTIO_GPU_CAPSET_VENUS: u32 = 4;
/// Bound boot-time diagnostic requests even if a device reports more slots.
pub const MAX_CAPSET_INFO_REQUESTS: u32 = 16;

/// Host-advertised Venus prerequisites, not evidence of a working Vulkan backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VenusPrerequisites {
    /// Venus capset was not observed in the examined slots.
    NotObserved,
    /// A Venus capset was observed but a required transport flag was absent.
    MissingTransport,
    /// A Venus capset and both required transport flags were observed.
    Advertised,
}

/// Classifies the observed Venus capset and the host's offered feature bits.
/// It does not validate the capset payload or enable a Vulkan context.
pub fn venus_prerequisites(offered: u64, venus_capset_observed: bool) -> VenusPrerequisites {
    let required = VIRTIO_GPU_F_RESOURCE_BLOB | VIRTIO_GPU_F_CONTEXT_INIT;
    if !venus_capset_observed {
        VenusPrerequisites::NotObserved
    } else if offered & required != required {
        VenusPrerequisites::MissingTransport
    } else {
        VenusPrerequisites::Advertised
    }
}

/// Whether the given capset identifier is Mesa's Venus wire protocol.
pub fn is_venus_capset(id: u32) -> bool {
    id == VIRTIO_GPU_CAPSET_VENUS
}

const CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const CMD_RESOURCE_UNREF: u32 = 0x0102;
const CMD_SET_SCANOUT: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0104;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;
const CMD_GET_CAPSET_INFO: u32 = 0x0108;
const CMD_CTX_CREATE: u32 = 0x0200;
const CMD_CTX_ATTACH_RESOURCE: u32 = 0x0202;
const CMD_RESOURCE_CREATE_3D: u32 = 0x0204;
const CMD_TRANSFER_TO_HOST_3D: u32 = 0x0205;
const CMD_SUBMIT_3D: u32 = 0x0207;

const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const RESP_OK_CAPSET_INFO: u32 = 0x1102;

/// Флаг заголовка: команда несёт fence.
const FLAG_FENCE: u32 = 1;

/// Ошибки драйвера.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuError {
    /// Ошибка транспорта virtio.
    Transport(VirtioError),
    /// Устройство ответило кодом ошибки (`0x12xx`).
    Device(u32),
    /// A command stream exceeds the 32-bit virtio descriptor length.
    SubmissionTooLarge,
}

impl From<VirtioError> for GpuError {
    fn from(e: VirtioError) -> Self {
        GpuError::Transport(e)
    }
}

/// Параметры 3D-ресурса (`virtio_gpu_resource_create_3d`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resource3d {
    /// `PIPE_BUFFER` = 0, `PIPE_TEXTURE_2D` = 2.
    pub target: u32,
    /// Формат virgl (`VIRGL_FORMAT_*`).
    pub format: u32,
    /// Флаги привязки (`VIRGL_BIND_*`).
    pub bind: u32,
    /// Ширина (для буфера — размер в байтах).
    pub width: u32,
    /// Высота.
    pub height: u32,
}

/// Кодировщик заголовка управляющей команды (24 байта).
fn hdr(out: &mut Vec<u8>, ty: u32, flags: u32, fence: u64, ctx: u32) {
    out.extend_from_slice(&ty.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&fence.to_le_bytes());
    out.extend_from_slice(&ctx.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
}

fn put(out: &mut Vec<u8>, vals: &[u32]) {
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Counts activity on the asynchronous control queue since the last sample.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueueStats {
    /// Commands successfully added to the asynchronous queue.
    pub queued: u64,
    /// Explicit doorbell notifications without a wait.
    pub kicks: u64,
    /// Nonempty drains explicitly requested by the renderer.
    pub frame_drains: u64,
    /// Nonempty drains triggered by insufficient descriptors.
    pub pressure_drains: u64,
    /// Nonempty drains before a synchronous control command.
    pub sync_drains: u64,
    /// Completed command batches reclaimed without kicking or waiting.
    pub ready_batches: u64,
    /// Request and response buffers obtained from completed batches.
    pub reused_buffers: u64,
}

/// Драйвер virtio-gpu.
pub struct VirtioGpu {
    pci: VirtioPci,
    ctrl: Virtqueue,
    _cursor: Option<Virtqueue>,
    /// Устройство поддерживает virgl 3D.
    pub virgl: bool,
    /// Число scanout'ов (мониторов).
    pub scanouts: u32,
    /// Feature bits offered by the device, including flags not negotiated.
    pub offered_features: u64,
    accepted: u64,
    timeout: Option<(fn() -> u64, u64)>,
    compositor: Option<venus::Resident>,
    /// Number of capability sets advertised in the device configuration.
    pub num_capsets: u32,
    next_res: u32,
    fence: u64,
    pending: queue::Buffers,
    queue_stats: QueueStats,
    /// Последняя ошибка устройства (для диагностики).
    pub last_error: Option<u32>,
}

unsafe impl Send for VirtioGpu {}

impl VirtioGpu {
    /// Инициализирует устройство: фичи (virgl, EDID), управляющая очередь.
    pub fn init(dev: &PciDevice) -> Result<VirtioGpu, GpuError> {
        let mut pci = VirtioPci::probe(dev)?;
        let mut wanted = VIRTIO_GPU_F_VIRGL | VIRTIO_GPU_F_EDID;
        if pci.shared.is_some() {
            wanted |= VIRTIO_GPU_F_CONTEXT_INIT | VIRTIO_GPU_F_RESOURCE_BLOB;
        }
        let (offered_features, feats) = pci.negotiate_with_offer(wanted)?;
        let ctrl = pci.setup_queue(0, 256)?;
        // Очередь курсора (1) тоже включаем, но курсор рисует сама оболочка.
        let cursor = pci.setup_queue(1, 16).ok();
        pci.driver_ok();
        let scanouts = pci.device_cfg_u32(8);
        let num_capsets = pci.checked_device_cfg_u32(12).unwrap_or(0);
        Ok(VirtioGpu {
            pci,
            ctrl,
            _cursor: cursor,
            virgl: feats & VIRTIO_GPU_F_VIRGL != 0,
            scanouts,
            offered_features,
            accepted: feats,
            timeout: None,
            compositor: None,
            num_capsets,
            next_res: 1,
            fence: 1,
            pending: queue::Buffers::default(),
            queue_stats: QueueStats::default(),
            last_error: None,
        })
    }

    /// Stop drawing after a control timeout. A fresh device needs fresh rings.
    pub fn timed_out(&self) -> bool {
        self.ctrl.timed_out()
    }

    /// Retire the device and acknowledge that all external backing can be
    /// released. If reset fails, keep the queues and transfers allocated.
    /// The caller must then keep its own backing allocations alive too.
    pub fn shutdown(mut self) -> bool {
        if !self.timed_out() {
            let _ = self.release_display();
        }
        if self.pci.reset().is_ok() {
            true
        } else {
            core::mem::forget(self);
            false
        }
    }

    /// Bound synchronous and batched control waits in units of a
    /// monotonic clock. A broken renderer must not block desktop startup.
    pub fn set_control_timeout(&mut self, ticks: fn() -> u64, limit: u64) {
        self.timeout = (limit != 0).then_some((ticks, limit));
    }

    fn wait_control(&mut self) -> Result<(), super::virtio::VirtioError> {
        if let Some((clock, limit)) = self.timeout {
            let start = clock();
            self.ctrl.wait_while(|| clock().wrapping_sub(start) < limit)
        } else {
            self.ctrl.wait_all()
        }
    }

    /// Синхронная команда с ответом заданного размера.
    fn call(&mut self, req: Vec<u8>, resp_len: usize) -> Result<Vec<u8>, GpuError> {
        if !self.pending.is_empty() {
            self.queue_stats.sync_drains = self.queue_stats.sync_drains.saturating_add(1);
            self.drain()?;
        }
        let mut resp = vec![0u8; resp_len.max(24)];
        self.ctrl.push(&[(req.as_ptr() as u64, req.len() as u32)],
            &[(resp.as_mut_ptr() as u64, resp.len() as u32)])?;
        self.ctrl.kick();
        if let Err(error) = self.wait_control() {
            // Keep all descriptors alive until an acknowledged device reset.
            self.pending.keep_in_flight(req, resp);
            return Err(error.into());
        }
        Ok(resp)
    }

    fn resp_type(resp: &[u8]) -> u32 {
        u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]])
    }

    /// Ставит команду в очередь без ожидания (буферы живут до [`VirtioGpu::wait`]).
    fn queue(&mut self, req: Vec<u8>) -> Result<(), GpuError> {
        if self.ctrl.free_count() < 2 && !self.pending.is_empty() {
            self.queue_stats.pressure_drains = self.queue_stats.pressure_drains.saturating_add(1);
            self.drain()?;
        }
        self.pending.push(&mut self.ctrl, req)?;
        self.queue_stats.queued = self.queue_stats.queued.saturating_add(1);
        Ok(())
    }

    /// Notifies the device about queued commands without waiting for completion.
    pub fn kick(&mut self) {
        self.queue_stats.kicks = self.queue_stats.kicks.saturating_add(1);
        self.ctrl.kick();
    }

    /// Returns and resets the queue counters without touching the device.
    pub fn take_queue_stats(&mut self) -> QueueStats {
        self.queue_stats.reused_buffers = core::mem::take(&mut self.pending.reused);
        core::mem::take(&mut self.queue_stats)
    }

    /// Poll an already kicked control queue without waiting. True means
    /// all outstanding responses were checked. False leaves every DMA buffer
    /// owned by the queue and does not change the renderer's frame limit.
    pub fn poll_complete(&mut self) -> Result<bool, GpuError> {
        if self.pending.is_empty() { return Ok(true); }
        let ready = self.pending.poll(&mut self.ctrl, &mut self.last_error)?;
        if ready {
            self.queue_stats.ready_batches = self.queue_stats.ready_batches.saturating_add(1);
        }
        Ok(ready)
    }

    /// Waits for current queued commands when the renderer requires it.
    /// Returns a transport or device error if the drain cannot complete.
    pub fn wait(&mut self) -> Result<(), GpuError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        self.queue_stats.frame_drains = self.queue_stats.frame_drains.saturating_add(1);
        self.drain()
    }

    /// Drains nonempty async submissions and releases their owned buffers
    /// after completion. Returns a transport or device failure.
    fn drain(&mut self) -> Result<(), GpuError> {
        self.ctrl.kick();
        self.wait_control()?;
        self.pending.retire(&mut self.last_error)
    }

    /// Разрешения включённых дисплеев.
    pub fn display_info(&mut self) -> Result<Vec<(u32, u32)>, GpuError> {
        Ok(self.scanout_info()?.into_iter().map(|s| (s.width, s.height)).collect())
    }

    /// Сведения о наборе возможностей (capset) `index`: (id, версия, размер).
    pub fn capset_info(&mut self, index: u32) -> Result<(u32, u32, u32), GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_GET_CAPSET_INFO, 0, 0, 0);
        put(&mut req, &[index, 0]);
        let resp = self.call(req, 40)?;
        if Self::resp_type(&resp) != RESP_OK_CAPSET_INFO {
            return Err(GpuError::Device(Self::resp_type(&resp)));
        }
        let rd = |o: usize| u32::from_le_bytes(resp[o..o + 4].try_into().unwrap());
        Ok((rd(24), rd(28), rd(32)))
    }

    /// Создаёт 3D-контекст virgl с номером `ctx`.
    pub fn ctx_create(&mut self, ctx: u32, name: &str) -> Result<(), GpuError> {
        self.context(ctx, name, 0)
    }

    fn context(&mut self, ctx: u32, name: &str, protocol:u32) -> Result<(), GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_CTX_CREATE, 0, 0, ctx);
        let n = name.len().min(63);
        put(&mut req, &[n as u32, protocol]);
        let mut debug = [0u8; 64];
        debug[..n].copy_from_slice(&name.as_bytes()[..n]);
        req.extend_from_slice(&debug);
        self.expect_ok(req)
    }

    fn expect_ok(&mut self, req: Vec<u8>) -> Result<(), GpuError> {
        let resp = self.call(req, 24)?;
        match Self::resp_type(&resp) {
            RESP_OK_NODATA => Ok(()),
            e => Err(GpuError::Device(e)),
        }
    }

    /// Создаёт 3D-ресурс и привязывает его к контексту `ctx`.
    ///
    /// Возвращает: идентификатор ресурса (он же handle в потоке virgl).
    pub fn resource_create_3d(&mut self, ctx: u32, r: Resource3d) -> Result<u32, GpuError> {
        let id = self.next_res;
        self.next_res += 1;
        let mut req = Vec::new();
        hdr(&mut req, CMD_RESOURCE_CREATE_3D, 0, 0, ctx);
        // resource_id, target, format, bind, width, height, depth,
        // array_size, last_level, nr_samples, flags, padding
        put(&mut req, &[id, r.target, r.format, r.bind, r.width, r.height, 1, 1, 0, 0, 0, 0]);
        self.expect_ok(req)?;
        let mut req = Vec::new();
        hdr(&mut req, CMD_CTX_ATTACH_RESOURCE, 0, 0, ctx);
        put(&mut req, &[id, 0]);
        self.expect_ok(req)?;
        Ok(id)
    }

    /// Создаёт 2D-ресурс (режим без virgl). Формат 1 — B8G8R8A8.
    pub fn resource_create_2d(&mut self, format: u32, w: u32, h: u32) -> Result<u32, GpuError> {
        let id = self.next_res;
        self.next_res += 1;
        let mut req = Vec::new();
        hdr(&mut req, CMD_RESOURCE_CREATE_2D, 0, 0, 0);
        put(&mut req, &[id, format, w, h]);
        self.expect_ok(req)?;
        Ok(id)
    }

    /// Подключает гостевую память (непрерывную) как хранилище ресурса.
    pub fn attach_backing(&mut self, res: u32, addr: u64, len: u32) -> Result<(), GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_RESOURCE_ATTACH_BACKING, 0, 0, 0);
        put(&mut req, &[res, 1]);
        req.extend_from_slice(&addr.to_le_bytes());
        put(&mut req, &[len, 0]);
        self.expect_ok(req)
    }

    /// Назначает ресурс изображением scanout'а (монитора).
    pub fn set_scanout(&mut self, scanout: u32, res: u32, w: u32, h: u32) -> Result<(), GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_SET_SCANOUT, 0, 0, 0);
        put(&mut req, &[0, 0, w, h, scanout, res]);
        self.expect_ok(req)
    }

    /// Копирует область гостевой памяти ресурса в его копию на GPU хоста.
    ///
    /// Принимает: контекст, ресурс, прямоугольник `x, y, w, h` (для буфера —
    /// `x` = смещение, `w` = длина в байтах), смещение в backing, шаг строки.
    pub fn transfer_to_host_3d(&mut self, ctx: u32, res: u32, x: u32, y: u32, w: u32, h: u32, offset: u64, stride: u32) -> Result<(), GpuError> {
        let mut req = self.pending.take(72);
        hdr(&mut req, CMD_TRANSFER_TO_HOST_3D, 0, 0, ctx);
        put(&mut req, &[x, y, 0, w, h, 1]);
        req.extend_from_slice(&offset.to_le_bytes());
        put(&mut req, &[res, 0, stride, 0]);
        self.queue(req)
    }

    /// 2D-передача (режим без virgl).
    pub fn transfer_to_host_2d(&mut self, res: u32, x: u32, y: u32, w: u32, h: u32, offset: u64) -> Result<(), GpuError> {
        let mut req = self.pending.take(56);
        hdr(&mut req, CMD_TRANSFER_TO_HOST_2D, 0, 0, 0);
        put(&mut req, &[x, y, w, h]);
        req.extend_from_slice(&offset.to_le_bytes());
        put(&mut req, &[res, 0]);
        self.queue(req)
    }

    /// Отправляет поток команд virgl (`dwords`) в контекст `ctx`.
    pub fn submit_3d(&mut self, ctx: u32, dwords: &[u32]) -> Result<(), GpuError> {
        let req = self.pending.submit_3d(ctx, self.fence, dwords)?;
        self.fence += 1;
        self.queue(req)
    }

    /// Показывает обновлённую область ресурса на экране.
    pub fn flush(&mut self, res: u32, w: u32, h: u32) -> Result<(), GpuError> {
        self.flush_rect(res, 0, 0, w, h)
    }

    /// Present just the damaged portion of a resource after a transfer.
    pub fn flush_rect(&mut self, res: u32, x: u32, y: u32, w: u32, h: u32) -> Result<(), GpuError> {
        let mut req = self.pending.take(48);
        hdr(&mut req, CMD_RESOURCE_FLUSH, 0, 0, 0);
        put(&mut req, &[x, y, w, h, res, 0]);
        self.queue(req)
    }

    /// Удаляет ресурс (освобождает память на хосте).
    pub fn resource_unref(&mut self, res: u32) -> Result<(), GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_RESOURCE_UNREF, 0, 0, 0);
        put(&mut req, &[res, 0]);
        self.expect_ok(req)
    }

    /// Изменилась ли конфигурация дисплея (окно QEMU сменило размер).
    ///
    /// Читает `events_read` и подтверждает событие через `events_clear`.
    pub fn display_changed(&mut self) -> bool {
        const EVENT_DISPLAY: u32 = 1;
        let ev = self.pci.device_cfg_u32(0);
        if ev & EVENT_DISPLAY != 0 {
            self.pci.set_device_cfg_u32(4, EVENT_DISPLAY);
            return true;
        }
        false
    }

    /// Описание устройства для журнала.
    pub fn describe(&self) -> String {
        alloc::format!(
            "virtio-gpu {:02x}:{:02x}.{} virgl={} scanouts={}",
            self.pci.address.bus,
            self.pci.address.device,
            self.pci.address.function,
            self.virgl,
            self.scanouts
        )
    }
}

#[cfg(test)]
mod capability_tests {
    use super::*;

    #[test]
    fn venus_requires_capset_blob_and_context_init() {
        let caps = VIRTIO_GPU_F_RESOURCE_BLOB | VIRTIO_GPU_F_CONTEXT_INIT;
        assert_eq!(venus_prerequisites(caps, false), VenusPrerequisites::NotObserved);
        for incomplete in [0, VIRTIO_GPU_F_RESOURCE_BLOB, VIRTIO_GPU_F_CONTEXT_INIT] {
            assert_eq!(venus_prerequisites(incomplete, true), VenusPrerequisites::MissingTransport);
        }
        assert_eq!(venus_prerequisites(caps, true), VenusPrerequisites::Advertised);
        assert!(is_venus_capset(4));
        assert!(![0, 1, 2, 3, 5, u32::MAX].into_iter().any(is_venus_capset));
    }
}
