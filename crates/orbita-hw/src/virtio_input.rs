//! Драйвер `virtio-input` (QEMU `virtio-tablet-pci`): абсолютный указатель.
//!
//! Планшет сообщает координаты курсора хоста в диапазоне `0..=max` по
//! каждой оси, поэтому мышь в окне QEMU работает без «захвата» и сразу
//! совпадает с курсором Windows. События — структуры evdev Linux.

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use crate::pci::PciDevice;
use crate::virtio::{VirtioError, VirtioPci, Virtqueue};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const REL_WHEEL: u16 = 8;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const CFG_ABS_INFO: u8 = 0x12;
const CFG_ID_SERIAL: u8 = 2;

fn display_binding(serial:&[u8])->Option<u8>{
    match serial.strip_prefix(b"orbita-panel-")? {
        [n @ b'0'..=b'3']=>Some(n-b'0'),
        _=>None,
    }
}

fn read_binding(pci:&VirtioPci)->Option<u8>{
    pci.set_device_cfg_u8(0,CFG_ID_SERIAL);
    pci.set_device_cfg_u8(1,0);
    let size=pci.device_cfg_u8(2) as usize;
    let mut serial=[0u8;14];
    if size!=serial.len(){return None}
    for (i,c) in serial.iter_mut().enumerate(){*c=pci.device_cfg_u8(8+i);}
    display_binding(&serial)
}


const EVENT_BUFFERS: usize = 64;

/// Накопленное состояние указателя.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PointerState {
    /// X в долях ширины экрана `0..=1`.
    pub x: f32,
    /// Y в долях высоты `0..=1`.
    pub y: f32,
    /// Кнопки: бит 0 — левая, 1 — правая, 2 — средняя.
    pub buttons: u8,
    /// Накопленная прокрутка (щелчки колеса, вверх — положительно).
    pub wheel: i32,
    /// Были ли события с момента прошлого чтения.
    pub moved: bool,
}

/// Драйвер планшета.
pub struct VirtioTablet {
    _pci: VirtioPci,
    eventq: Virtqueue,
    // A configured queue must own its descriptors until device reset.
    _status: Option<Virtqueue>,
    panel: Option<u8>,
    buffers: Vec<[u8; 8]>,
    head_to_buf: Vec<u16>,
    max_x: f32,
    max_y: f32,
    pending: PointerReports,
}

unsafe impl Send for VirtioTablet {}

impl VirtioTablet {
    /// Инициализирует устройство и заполняет очередь событий.
    pub fn init(dev: &PciDevice) -> Result<VirtioTablet, VirtioError> {
        let mut pci = VirtioPci::probe(dev)?;
        pci.negotiate(0)?;
        let panel=read_binding(&pci);
        let mut eventq = pci.setup_queue(0, EVENT_BUFFERS as u16)?;
        let _status = pci.setup_queue(1, 8).ok();
        pci.driver_ok();
        let axis_max = |pci: &VirtioPci, axis: u8| -> f32 {
            pci.set_device_cfg_u8(0, CFG_ABS_INFO);
            pci.set_device_cfg_u8(1, axis);
            // data.abs: min (+8), max (+12)
            let max = pci.checked_device_cfg_u32(12).unwrap_or(0);
            if max == 0 { 32767.0 } else { max as f32 }
        };
        let max_x = axis_max(&pci, 0);
        let max_y = axis_max(&pci, 1);
        let n = (eventq.size() as usize).min(EVENT_BUFFERS);
        let mut buffers = vec![[0u8; 8]; n];
        let mut head_to_buf = vec![0u16; eventq.size() as usize];
        for (i, b) in buffers.iter_mut().enumerate() {
            let head = eventq.push(&[], &[(b.as_mut_ptr() as u64, 8)])?;
            head_to_buf[head as usize] = i as u16;
        }
        eventq.kick();
        Ok(VirtioTablet {
            _pci: pci,
            eventq,
            _status,
            panel,
            buffers,
            head_to_buf,
            max_x,
            max_y,
            pending: PointerReports::default(),
        })
    }

    /// Optional binding to a virtual monitor explicitly created by the
    /// Orbita VM launcher. Ordinary tablets address the entire desktop.
    pub fn panel(&self)->Option<u8> {self.panel}

    /// Разбирает пришедшие события и возвращает текущее состояние.
    ///
    /// Поле `wheel` и флаг `moved` сбрасываются после чтения.
    pub fn poll(&mut self) -> PointerState {
        if let Some(report) = self.pending.reports.pop_front() {
            return report;
        }
        // A single batch can contain several complete clicks. Drain at most
        // one ring, returning its descriptors only after collecting the batch.
        let mut requeue = [0usize; EVENT_BUFFERS];
        let mut count = 0;
        while count < EVENT_BUFFERS {
            let Some((head, len)) = self.eventq.pop_used() else {
                break;
            };
            let bi = self.head_to_buf[head as usize] as usize;
            let b = self.buffers[bi];
            if len == 8 {
                self.pending.feed(
                    u16::from_le_bytes([b[0], b[1]]),
                    u16::from_le_bytes([b[2], b[3]]),
                    i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                    self.max_x,
                    self.max_y,
                );
            }
            requeue[count] = bi;
            count += 1;
        }
        for &bi in &requeue[..count] {
            let addr = self.buffers[bi].as_mut_ptr() as u64;
            if let Ok(head) = self.eventq.push(&[], &[(addr, 8)]) {
                self.head_to_buf[head as usize] = bi as u16;
            }
        }
        if count != 0 {
            self.eventq.kick();
        }
        self.pending
            .reports
            .pop_front()
            .unwrap_or(self.pending.committed)
    }
}

/// Only expose complete SYN_REPORT packets. Coalesce motion but preserve
/// every button edge, including paired down/up reports from one slow frame.
struct PointerReports {
    current: PointerState,
    committed: PointerState,
    last_edge: bool,
    reports: alloc::collections::VecDeque<PointerState>,
}

impl Default for PointerReports {
    fn default() -> Self {
        let initial = PointerState {
            x: 0.5,
            y: 0.5,
            ..Default::default()
        };
        Self {
            current: initial,
            committed: initial,
            last_edge: false,
            reports: Default::default(),
        }
    }
}

impl PointerReports {
    fn feed(&mut self, ty: u16, code: u16, value: i32, max_x: f32, max_y: f32) {
        let s = &mut self.current;
        match (ty, code) {
            (EV_ABS, ABS_X) => s.x = (value as f32 / max_x).clamp(0., 1.),
            (EV_ABS, ABS_Y) => s.y = (value as f32 / max_y).clamp(0., 1.),
            (EV_KEY, BTN_LEFT | BTN_RIGHT | BTN_MIDDLE) => {
                let bit = 1 << (code - BTN_LEFT);
                if value != 0 {
                    s.buttons |= bit;
                } else {
                    s.buttons &= !bit;
                }
            }
            (EV_REL, REL_WHEEL) => s.wheel = s.wheel.saturating_add(value),
            (EV_SYN, 0) => {
                if s.moved {
                    if let Some(last) = self
                        .reports
                        .back_mut()
                        .filter(|p| p.buttons == 0 && s.buttons == 0 && !self.last_edge)
                    {
                        // Only combine pure unpressed motion, never drag endpoints.
                        let wheel = last.wheel.saturating_add(s.wheel);
                        *last = PointerState { wheel, ..*s };
                    } else {
                        self.reports.push_back(*s);
                    }
                    self.last_edge = self.committed.buttons != s.buttons;
                    s.wheel = 0;
                    s.moved = false;
                    self.committed = *s;
                }
                return;
            }
            _ => return,
        }
        s.moved = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_double_click_survives_one_poll_batch() {
        let mut queue = PointerReports::default();
        for value in [1, 0, 1, 0] {
            queue.feed(EV_KEY, BTN_LEFT, value, 1., 1.);
            queue.feed(EV_SYN, 0, 0, 1., 1.);
        }
        assert_eq!(
            queue.reports.iter().map(|s| s.buttons).collect::<Vec<_>>(),
            [1, 0, 1, 0]
        );
        assert_eq!(queue.committed.buttons, 0);
        assert!(!queue.committed.moved);
    }

    #[test]
    fn motion_waits_for_sync_and_wheel_is_consumed_once() {
        let mut queue = PointerReports::default();
        for value in 1..=3 {
            queue.feed(EV_ABS, ABS_X, value, 4., 4.);
            assert_ne!(queue.committed.x, value as f32 / 4.);
            queue.feed(EV_REL, REL_WHEEL, 1, 4., 4.);
            queue.feed(EV_SYN, 0, 0, 4., 4.);
        }
        let report = queue.reports.pop_front().unwrap();
        assert_eq!((report.x, report.wheel), (0.75, 3));
        assert_eq!(queue.committed.wheel, 0);
        assert!(queue.reports.is_empty());
    }
}

#[test]
fn only_the_launcher_serial_binds_a_local_pointer() {
    assert_eq!(display_binding(b"orbita-panel-0"),Some(0));
    assert_eq!(display_binding(b"orbita-panel-3"),Some(3));
    for other in ["", "3", "orbita-panel-4", "orbita-panel-00","orbita-panel-1x","vendor-tablet"] {
        assert_eq!(display_binding(other.as_bytes()),None);
    }
}
