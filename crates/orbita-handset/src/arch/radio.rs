//! The board profile connects a single emulated AT device to console 0.
//! PL011 logs are physically separate. There is no access to host telephony.
use super::bus::{Memory, Port};
use orbita_mobile::{Action, Devices, Modem};
use virtio_drivers::device::console::VirtIOConsole;
pub struct Radio {
    dev: VirtIOConsole<Memory, Port>,
    state: Modem,
    reported: bool,
    previous: Devices,
}
impl Radio {
    pub fn new(port: Port) -> Option<Self> {
        Some(Self {
            dev: VirtIOConsole::new(port).ok()?,
            state: Modem::new(true),
            reported: false,
            previous: Devices::default(),
        })
    }
    pub fn poll(&mut self, ms: u64) -> Devices {
        let _ = self.dev.ack_interrupt();
        let mut input = [0; 512];
        let mut n = 0;
        while n < input.len() {
            let Ok(Some(c)) = self.dev.recv(true) else {
                break;
            };
            input[n] = c;
            n += 1;
        }
        if n > 0 {
            self.state.input(ms, &input[..n]);
        }
        self.state
            .poll(ms, |bytes| self.dev.send_bytes(bytes).is_ok());
        let data = self.state.devices();
        if !self.reported && (data.battery.is_some() || data.radio.is_some() || n > 0) {
            self.reported = true;
            log!("ARM64 modem response");
        }
        if data.battery != self.previous.battery {
            log!("ARM64 battery {:?}", data.battery);
        }
        if data.radio != self.previous.radio {
            // Only service and call states go to the diagnostic UART.
            // Never print a subscriber number or the contents of an AT line.
            if let Some(r) = data.radio {
                log!(
                    "ARM64 radio sim={:?} mode={} service={:?} airplane={} call={:?}",
                    r.sim,
                    r.access.label(),
                    r.registration,
                    r.airplane,
                    r.call.map(|c| c.phase)
                );
            } else {
                log!("ARM64 radio removed");
            }
        }
        self.previous = data;
        data
    }
    pub fn act(&mut self, ms: u64, action: Action) -> bool {
        self.state.submit(ms, action)
    }
}
