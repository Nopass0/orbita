//! VirtIO serial camera. The main loop drains completed descriptors
//! even after the view closes. Only a foreground read can send a request.
use super::{PlatformDevices, Port, Serial, Service};
use orbita_mobile::camera::{Capture, Receiver, TIMEOUT_MS};

#[derive(Default)]
pub(super) struct State {
    port: Option<Port>,
    receiver: Receiver,
    now: u64,
    last_read: Option<u64>,
}

impl State {
    pub(super) fn poll(&mut self, bus: &mut Serial, ms: u64) {
        self.now = ms;
        let current = bus.port(Service::Camera);
        if current != self.port {
            self.port = current;
            self.receiver.reset();
            self.last_read = None;
            orbita_std::println!("Orbita OS: virtual camera connected={}", current.is_some());
        }
        if self
            .last_read
            .is_some_and(|last| ms.saturating_sub(last) > TIMEOUT_MS)
        {
            self.receiver.reset();
            self.last_read = None;
        }
        if let Some(port) = current {
            bus.read(port, |bytes| self.receiver.input(bytes));
        }
    }
}

impl PlatformDevices {
    pub(in crate::gui) fn camera_frame(&mut self, owner: u64) -> Capture {
        let state = &mut self.camera;
        let (Some(port), Some(bus)) = (state.port, &mut self.serial) else {
            return Capture::Offline;
        };
        state.last_read = Some(state.now);
        state
            .receiver
            .poll(owner, state.now, |bytes| bus.try_send(port, bytes))
    }
}
