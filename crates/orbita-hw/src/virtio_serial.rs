//! Bounded, non-blocking VirtIO console transport.
//!
//! Named device ports are distinct from the primary text console. Negotiating
//! MULTIPORT and waiting for ADD, NAME and OPEN prevents AT traffic from ever
//! reaching an arbitrary console, a guest agent, or an unrelated virtserialport.
//! All DMA buffers remain allocated until device reset has completed.

use crate::{
    PciDevice,
    virtio::{VIRTIO_F_VERSION_1, VirtioError, VirtioPci, Virtqueue},
};
use alloc::{boxed::Box, vec, vec::Vec};

const MULTIPORT: u64 = 1 << 1;
const DEPTH: usize = 16;
const DATA: usize = orbita_mobile::nearby::MAX_FRAME;
const CONTROL: usize = 128;
const MAX_PORTS: usize = 5;
pub use orbita_mobile::ports::Service;
use orbita_mobile::ports::{Message, State, queues};

struct Pipe<const SIZE: usize> {
    rx: Virtqueue,
    tx: Virtqueue,
    incoming: Vec<[u8; SIZE]>,
    outgoing: Vec<[u8; SIZE]>,
    rx_slots: [u8; DEPTH],
    tx_slots: [u8; DEPTH],
    available: u32,
}

impl<const SIZE: usize> Pipe<SIZE> {
    fn new(pci: &mut VirtioPci, index: (u16, u16)) -> Result<Self, VirtioError> {
        let rx = pci.setup_queue(index.0, DEPTH as u16)?;
        let tx = pci.setup_queue(index.1, DEPTH as u16)?;
        let incoming = vec![[0; SIZE]; rx.size() as usize];
        let outgoing = vec![[0; SIZE]; tx.size() as usize];
        let available = (1u32 << outgoing.len()) - 1;
        Ok(Self {
            rx,
            tx,
            incoming,
            outgoing,
            rx_slots: [0; DEPTH],
            tx_slots: [0; DEPTH],
            available,
        })
    }

    fn supply(&mut self, slot: usize) -> Result<(), VirtioError> {
        let addr = self.incoming[slot].as_mut_ptr() as u64;
        let head = self.rx.push(&[], &[(addr, SIZE as u32)])?;
        self.rx_slots[head as usize] = slot as u8;
        Ok(())
    }

    fn prime(&mut self) -> Result<(), VirtioError> {
        for slot in 0..self.incoming.len() {
            self.supply(slot)?;
        }
        self.rx.kick();
        Ok(())
    }

    fn reclaim(&mut self) {
        for _ in 0..DEPTH {
            let Some((head, _)) = self.tx.pop_used() else {
                break;
            };
            self.available |= 1 << self.tx_slots[head as usize];
        }
    }

    fn send(&mut self, bytes: &[u8]) -> bool {
        self.reclaim();
        if bytes.is_empty() || bytes.len() > SIZE || self.available == 0 {
            return false;
        }
        let slot = self.available.trailing_zeros() as usize;
        let buf = &mut self.outgoing[slot];
        buf[..bytes.len()].copy_from_slice(bytes);
        let Ok(head) = self.tx.push(&[(buf.as_ptr() as u64, bytes.len() as u32)], &[]) else {
            return false;
        };
        self.tx_slots[head as usize] = slot as u8;
        self.available &= !(1 << slot);
        self.tx.kick();
        true
    }

    fn receive(&mut self, mut visit: impl FnMut(&[u8])) {
        // Only return the buffers after the whole batch is consumed. The
        // device cannot overwrite a slice still borrowed by the decoder.
        let mut recycle = [0u8; DEPTH];
        let mut count = 0;
        for entry in &mut recycle {
            let Some((head, len)) = self.rx.pop_used() else {
                break;
            };
            let slot = self.rx_slots[head as usize];
            *entry = slot;
            count += 1;
            if let Some(bytes) = self.incoming[slot as usize].get(..len as usize) {
                visit(bytes);
            }
        }
        if count > 0 {
            for &slot in &recycle[..count] {
                if self.supply(slot as usize).is_err() {
                    break;
                }
            }
            self.rx.kick();
        }
    }
}

struct Channel {
    state: State,
    pipe: Pipe<DATA>,
}

struct Rings {
    ports: Vec<Channel>,
    control: Pipe<CONTROL>,
    pending: alloc::collections::VecDeque<Message>,
}

/// A port lease becomes invalid on disconnect, remove or re-identification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    index: usize,
    generation: u64,
    service: Service,
}

impl Port {
    /// The exact service identity from PORT_NAME.
    pub fn service(self) -> Service {
        self.service
    }
}

/// Poll-driven controller with at most four named data ports plus port zero. Does no blocking sends.
pub struct Serial {
    pci: VirtioPci,
    rings: Option<Box<Rings>>,
}

impl Serial {
    /// Bind the controller and post permanently owned receive buffers.
    ///
    /// # Safety
    /// Caller owns this PCI function. The kernel heap must be physically
    /// contiguous, coherent and identity mapped for the life of the device.
    pub unsafe fn init(dev: &PciDevice) -> Result<Self, VirtioError> {
        if dev.vendor_id.0 != 0x1af4 || !matches!(dev.device_id.0, 0x1003 | 0x1043) {
            return Err(VirtioError::NoCapability);
        }
        let mut pci = VirtioPci::probe(dev)?;
        let required = MULTIPORT | VIRTIO_F_VERSION_1;
        if pci.negotiate(MULTIPORT)? & required != required {
            return Err(VirtioError::FeaturesRejected);
        }
        let offered = pci.checked_device_cfg_u32(4).ok_or(VirtioError::NoCapability)? as usize;
        let count = offered
            .min(MAX_PORTS)
            .min((pci.num_queues() as usize / 2).saturating_sub(1));
        if count < 2 {
            return Err(VirtioError::QueueUnavailable);
        }
        let mut ports = Vec::with_capacity(count);
        // No buffers are posted and DRIVER_OK stays clear until all queue
        // allocations succeed. Keep the reserved port 0 disabled on purpose.
        let control = Pipe::new(&mut pci, (2, 3))?;
        for index in 1..count {
            ports.push(Channel {
                state: State::default(),
                pipe: Pipe::new(&mut pci, queues(index as u8))?,
            });
        }
        let mut controller = Self {
            pci,
            rings: Some(Box::new(Rings {
                ports,
                control,
                pending: Default::default(),
            })),
        };
        controller.pci.driver_ok();
        let rings = controller.rings.as_mut().unwrap();
        rings.control.prime()?;
        for port in &mut rings.ports {
            port.pipe.prime()?;
        }
        let ready = Message::ready();
        if !rings.control.send(&ready.encode()) {
            return Err(VirtioError::QueueFull);
        }
        Ok(controller)
    }

    /// Consume a bounded batch of enumeration and hotplug events. The
    /// service must still be open when the caller submits a transaction.
    pub fn poll(&mut self) {
        let rings = self.rings.as_mut().unwrap();
        let Rings {
            ports,
            control,
            pending,
        } = rings.as_mut();
        control.receive(|data| {
            let Some((msg, extra)) = Message::parse(data) else {
                return;
            };
            let Some(index) = msg.port().checked_sub(1) else {
                return;
            };
            let Some(p) = ports.get_mut(index as usize) else {
                return;
            };
            let before = p.state;
            let reply = p.state.receive(msg, extra);
            if before.active().is_some() && before.generation() != p.state.generation() {
                p.pipe.receive(|_| {});
            }
            if let Some(ack) = reply {
                if pending.len() < DEPTH * 2 {
                    pending.push_back(ack);
                } else {
                    p.state.detach();
                }
            }
        });
        while let Some(front) = pending.front() {
            if !control.send(&front.encode()) {
                break;
            }
            pending.pop_front();
        }
    }

    /// Find an active port by its advertised service name.
    pub fn port(&self, service: Service) -> Option<Port> {
        self.rings
            .as_ref()?
            .ports
            .iter()
            .enumerate()
            .find_map(|(index, p)| {
                (p.state.active() == Some(service)).then_some(Port {
                    index,
                    generation: p.state.generation(),
                    service,
                })
            })
    }

    fn channel(&mut self, port: Port) -> Option<&mut Channel> {
        let p = self.rings.as_mut()?.ports.get_mut(port.index)?;
        (p.state.active() == Some(port.service) && p.state.generation() == port.generation).then_some(p)
    }

    /// Send up to 2048 bytes. If busy or disconnected the caller retains the
    /// complete message and can retry on a later tick.
    pub fn try_send(&mut self, port: Port, bytes: &[u8]) -> bool {
        self.channel(port).is_some_and(|c| c.pipe.send(bytes))
    }

    /// Deliver up to one queue of stream fragments in wire order. Framing
    /// belongs to the service and may span multiple descriptors.
    pub fn read(&mut self, port: Port, visit: impl FnMut(&[u8])) {
        if let Some(c) = self.channel(port) {
            c.pipe.receive(visit);
        }
    }
}

impl Drop for Serial {
    fn drop(&mut self) {
        // A device that did not acknowledge reset could still DMA into this
        // memory. In that case do not recycle the mapping into the kernel heap.
        if self.pci.reset().is_err()
            && let Some(rings) = self.rings.take()
        {
            let _ = Box::leak(rings);
        }
    }
}
