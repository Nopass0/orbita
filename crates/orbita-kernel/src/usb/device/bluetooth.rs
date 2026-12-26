//! USB HCI diagnostics for dedicated E0:01:01 adapters, test kit only.
//! The ordinary enumeration path never issues a class command. An explicit
//! click authorizes exactly two local information requests for this slot.
//! No H4 simulation rules are applicable to this transport.
use super::{Device, Dma, Event, Host, IOC, NORMAL, Result, Ring, interrupt_interval};
use core::{
    fmt::Write,
    num::NonZeroU8,
    sync::atomic::{AtomicU64, Ordering},
};
use orbita_hw::{
    bluetooth::usb::{Endpoints, Failure, Inspection, State},
    usb_control::SetupPacket,
};
use orbita_std::println;

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(super) struct Adapter {
    generation: u64,
    endpoints: Endpoints,
    query: Inspection,
    input: Ring,
    buffer: Dma,
    incoming: Option<u64>,
    outgoing: Option<u64>,
}

impl Adapter {
    pub(super) fn describe(&self, out: &mut alloc::string::String) {
        let _ = write!(out, " BluetoothHCI instance={} state=", self.generation);
        match self.query.state() {
            State::Idle => out.push_str("idle"),
            State::Queued | State::Reading => out.push_str("reading"),
            State::Complete { version: v, le } => {
                let _ = write!(
                    out,
                    "ready version={} revision={} company={} subversion={} le={}",
                    v.hci,
                    v.revision,
                    v.manufacturer,
                    v.subversion,
                    u8::from(le)
                );
            }
            State::Failed(reason) => match reason {
                Failure::Timeout => out.push_str("timeout"),
                Failure::Transfer => out.push_str("transfer"),
                Failure::Event => out.push_str("event"),
                Failure::Controller(code) => {
                    let _ = write!(out, "refused status={code}");
                }
            },
        }
    }

    pub(super) fn poll(&mut self, event: Event, blocked: &mut bool) {
        self.query.expire((super::now() * 1000.) as u64);
        let before = self.query.state();
        if event.ep == 1 && self.outgoing == Some(event.trb) {
            self.outgoing = None;
            if event.code == 1 && event.remaining == 0 {
                *blocked = false;
                self.query.control_complete();
            } else {
                self.query.transfer_error();
            }
        } else if event.ep == self.endpoints.events.dci && self.incoming == Some(event.trb) {
            self.incoming = None;
            let packet = self.endpoints.events.packet;
            let mut data = [0; 64];
            if let Ok(n) = event.length(usize::from(packet))
                && n <= data.len()
            {
                self.buffer.copy_out(&mut data[..n]);
                self.query.interrupt(&data[..n], packet);
            } else {
                self.query.transfer_error();
            }
        } else if event.ep == 1 && self.outgoing.is_some() && event.code != 1 {
            // Errors may identify a failed setup or data TRB, not status.
            self.query.transfer_error();
        }
        if before != self.query.state() {
            println!(
                "usb: HCI instance={} state={:?}",
                self.generation,
                self.query.state()
            );
        }
    }
}

impl Device {
    fn hci_attached(&self, host: &Host) -> bool {
        !host.failed && self.route.direct() && host.status(self.port) & ((1 << 17) | 3) == 3
    }

    /// Snapshot only. Do not touch hardware from a settings paint pass.
    pub(in crate::usb) fn bluetooth_status(&self) -> Option<State> {
        self.bluetooth.as_ref().map(|a| a.query.state())
    }

    pub(in crate::usb) fn inspect_hci(&mut self, host: &Host, generation: u64) -> bool {
        if self
            .bluetooth
            .as_ref()
            .is_none_or(|b| b.generation != generation)
            || !self.hci_attached(host)
        {
            return false;
        }
        self.bluetooth.as_mut().is_some_and(|b| b.query.authorize())
    }

    pub(super) fn setup_hci(
        &mut self,
        host: &mut Host,
        endpoints: Endpoints,
        config: NonZeroU8,
    ) -> Result<()> {
        let ep = endpoints.events;
        let interval =
            interrupt_interval(self.speed, ep.interval).ok_or("invalid interrupt interval")?;
        let generation = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "HCI generation exhausted")?;
        self.bluetooth = Some(Adapter {
            generation,
            endpoints,
            query: Inspection::default(),
            input: Ring::new(host.wide)?,
            buffer: Dma::new(4096, host.wide)?,
            incoming: None,
            outgoing: None,
        });
        let adapter = self.bluetooth.as_ref().ok_or("missing HCI transport")?;
        self.input.clear();
        self.input.write(1, 1 | (1 << ep.dci));
        self.slot_context(host.stride, ep.dci);
        let offset = (usize::from(ep.dci) + 1) * host.stride;
        let size = u32::from(ep.packet);
        self.input.write(offset, u32::from(interval) << 16);
        self.input.write(offset + 1, size << 16 | 7 << 3 | 3 << 1);
        self.input.put64(offset + 2, adapter.input.dma.address | 1);
        self.input.write(offset + 4, size | (size << 16));
        host.configure(self.slot, 12, &self.input)?;
        self.request(host, SetupPacket::set_configuration(config))?;
        println!(
            "usb: HCI port={} instance={generation} awaiting consent",
            self.port
        );
        Ok(())
    }

    pub(super) fn service_hci(&mut self, host: &Host, ms: u64) {
        let Some(bt) = self.bluetooth.as_ref() else {
            return;
        };
        if !matches!(bt.query.state(), State::Queued | State::Reading) || !self.hci_attached(host) {
            return;
        }
        let Some(bt) = self.bluetooth.as_mut() else {
            return;
        };
        let command = bt.query.next_command(ms);
        if bt.query.needs_interrupt() && bt.incoming.is_none() {
            let ep = bt.endpoints.events;
            let trb = bt
                .input
                .push(bt.buffer.address, u32::from(ep.packet), NORMAL | IOC | 4);
            bt.incoming = Some(trb);
            host.kick(self.slot, ep.dci);
        }
        if let Some(cmd) = command {
            // Only dedicated controllers reach this path. EP0 is never
            // shared with storage, a hub or another command. A late DMA
            // completion after timeout cannot start the next request.
            if self.blocked || bt.outgoing.is_some() {
                bt.query.transfer_error();
                return;
            }
            self.blocked = true;
            self.data.copy_in(&cmd.command());
            self.control.push(
                u64::from_le_bytes(cmd.setup()),
                8,
                2 << 10 | 1 << 6 | 2 << 16,
            );
            self.control.push(self.data.address, 3, 3 << 10);
            let status = self.control.push(0, 0, 4 << 10 | IOC | 1 << 16);
            bt.outgoing = Some(status);
            host.kick(self.slot, 1);
        }
    }
}
