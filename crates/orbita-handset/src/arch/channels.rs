//! One VirtIO MMIO console with up to four independently enumerated streams.
//! Never send requests to the boot console or to a port identified only by
//! its position. Each queue is polled, so a stalled peer cannot stall input.
use super::bus::{Memory, Port, sync};
use alloc::{boxed::Box, collections::VecDeque, vec::Vec};
use orbita_mobile::ports::{Message, Service, State, queues};
use virtio_drivers::{
    Error, Result,
    queue::{OwningQueue, VirtQueue},
    transport::{DeviceStatus, Transport},
};

const DEPTH: usize = 16;
const CHANNELS: usize = 4;
const SEND: usize = orbita_mobile::nearby::MAX_FRAME;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Features: u64 {
        const MULTIPORT = 1 << 1;
        const VERSION_1 = 1 << 32;
    }
}

struct Pipe<const BYTES: usize> {
    indices: (u16, u16),
    input: OwningQueue<Memory, DEPTH, BYTES>,
    output: VirtQueue<Memory, DEPTH>,
    buffer: Box<[u8; SEND]>,
    pending: Option<(u16, usize)>,
}

impl<const BYTES: usize> Pipe<BYTES> {
    fn new(port: &mut Port, indices: (u16, u16)) -> Result<Self> {
        let mut input = OwningQueue::new(VirtQueue::new(port, indices.0, false, false, false)?)?;
        let mut output = VirtQueue::new(port, indices.1, false, false, false)?;
        input.set_dev_notify(false);
        output.set_dev_notify(false);
        Ok(Self {
            indices,
            input,
            output,
            pending: None,
            buffer: Box::new([0; SEND]),
        })
    }

    fn start(&self, port: &mut Port) {
        if self.input.should_notify() {
            port.notify(self.indices.0);
        }
    }

    fn receive(&mut self, port: &mut Port, mut feed: impl FnMut(&[u8])) -> Result<()> {
        for _ in 0..DEPTH {
            let item = self.input.poll(port, |bytes| {
                feed(bytes);
                Ok(Some(()))
            })?;
            if item.is_none() {
                break;
            }
        }
        Ok(())
    }

    fn submit(&mut self, port: &mut Port, bytes: &[u8]) -> Result<bool> {
        if bytes.is_empty() || bytes.len() > SEND {
            return Err(Error::InvalidParam);
        }
        if let Some((token, len)) = self.pending {
            let Some(done) = self.output.peek_used() else {
                return Ok(false);
            };
            if done != token {
                return Err(Error::WrongToken);
            }
            // SAFETY: One outstanding descriptor. Its token, length and the
            // stable address of the private allocation match the original.
            unsafe {
                self.output
                    .pop_used(token, &[&self.buffer[..len]], &mut [])?;
            }
            self.pending = None;
        }
        let data = &mut self.buffer[..bytes.len()];
        data.copy_from_slice(bytes);
        // SAFETY: The driver does not write this allocation until reclaim.
        // The transport is reset before its queues and buffer are freed.
        let token = unsafe { self.output.add(&[data], &mut []) }?;
        self.pending = Some((token, bytes.len()));
        if self.output.should_notify() {
            port.notify(self.indices.1);
        }
        Ok(true)
    }
}

struct Channel {
    state: State,
    pipe: Pipe<4096>,
}

impl Channel {
    fn new(port: &mut Port, number: u8) -> Result<Self> {
        Ok(Self {
            state: State::default(),
            pipe: Pipe::new(port, queues(number))?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    index: usize,
    generation: u64,
    service: Service,
}

pub struct Bus {
    // Drop order matters. MmioTransport resets the device before DMA memory
    // is deallocated. No queues are advertised as ready before finish_init.
    port: Port,
    control: Pipe<128>,
    channels: Vec<Channel>,
    replies: VecDeque<Message>,
    failed: bool,
}

impl Bus {
    pub fn bind(mut port: Port) -> Result<Self> {
        if port.requires_legacy_layout() || port.read_device_features() & (1 << 33) != 0 {
            return Err(Error::Unsupported);
        }
        let required = Features::VERSION_1 | Features::MULTIPORT;
        if port.begin_init(required) != required
            || !port.get_status().contains(DeviceStatus::FEATURES_OK)
        {
            return Err(Error::Unsupported);
        }
        let advertised = port.read_config_space::<u32>(4)? as usize;
        // The advertised total includes the reserved port zero. Original
        // three-service setups must not touch queues 10/11 unless offered.
        if advertised < 4 {
            return Err(Error::Unsupported);
        }
        let count = (advertised - 1).min(CHANNELS);
        let control = Pipe::new(&mut port, (2, 3))?;
        let mut channels = Vec::with_capacity(count);
        for index in 1..=count {
            channels.push(Channel::new(&mut port, index as u8)?);
        }
        let mut bus = Self {
            port,
            control,
            channels,
            replies: VecDeque::with_capacity(DEPTH * 2),
            failed: false,
        };
        sync();
        bus.port.finish_init();
        bus.control.start(&mut bus.port);
        for channel in &bus.channels {
            channel.pipe.start(&mut bus.port);
        }
        bus.control
            .submit(&mut bus.port, &Message::ready().encode())?;
        Ok(bus)
    }

    fn enumerate(&mut self) -> Result<()> {
        let _ = self.port.ack_interrupt();
        let mut discard = [false; CHANNELS];
        self.control.receive(&mut self.port, |bytes| {
            let Some((message, extra)) = Message::parse(bytes) else {
                return;
            };
            let Some(index) = message.port().checked_sub(1).map(|p| p as usize) else {
                return;
            };
            let Some(channel) = self.channels.get_mut(index) else {
                return;
            };
            let previous = channel.state;
            if let Some(reply) = channel.state.receive(message, extra) {
                if self.replies.len() < 2 * DEPTH {
                    self.replies.push_back(reply);
                } else {
                    self.failed = true;
                }
            }
            discard[index] |=
                previous.active().is_some() && previous.generation() != channel.state.generation();
        })?;
        if self.failed {
            return Err(Error::IoError);
        }
        for (channel, drop) in self.channels.iter_mut().zip(discard) {
            if drop {
                channel.pipe.receive(&mut self.port, |_| {})?;
            }
        }
        while let Some(reply) = self.replies.front() {
            if !self.control.submit(&mut self.port, &reply.encode())? {
                break;
            }
            self.replies.pop_front();
        }
        Ok(())
    }

    pub fn poll(&mut self) -> bool {
        if self.failed {
            return false;
        }
        if let Err(e) = self.enumerate() {
            self.failed = true;
            log!("ARM64 serial disconnected ({e:?})");
        }
        !self.failed
    }

    pub fn session(&self, service: Service) -> Option<Session> {
        if self.failed {
            return None;
        }
        self.channels
            .iter()
            .enumerate()
            .find_map(|(index, channel)| {
                (channel.state.active() == Some(service)).then_some(Session {
                    index,
                    service,
                    generation: channel.state.generation(),
                })
            })
    }

    pub fn read(&mut self, session: Session, visit: impl FnMut(&[u8])) {
        if self.session(session.service) != Some(session) {
            return;
        }
        if self.channels[session.index]
            .pipe
            .receive(&mut self.port, visit)
            .is_err()
        {
            self.failed = true;
        }
    }

    pub fn write(&mut self, session: Session, bytes: &[u8]) -> bool {
        if self.session(session.service) != Some(session) {
            return false;
        }
        match self.channels[session.index]
            .pipe
            .submit(&mut self.port, bytes)
        {
            Ok(queued) => queued,
            Err(_) => {
                self.failed = true;
                false
            }
        }
    }
}
