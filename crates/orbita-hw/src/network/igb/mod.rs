//! Intel 82576 (8086:10c9 rev 01), copper physical function.
//! This profile has its own advanced RX/TX descriptors, not e1000 rings.
mod registers;
mod ring;

use crate::E1000Stats;
pub(super) use registers::Registers;
use ring::{Rx, Tx};

pub(super) struct Igb {
    regs: Registers,
    rx: Rx,
    tx: Tx,
    pub(super) stats: E1000Stats,
}

impl Igb {
    /// The PCI owner has masked bus mastering. It may enable it only
    /// after successfully publishing both rings and retaining this object.
    pub(super) fn probe(regs: Registers) -> Result<Self, &'static str> {
        let nic = Self {
            regs,
            rx: Rx::new()?,
            tx: Tx::new()?,
            stats: E1000Stats::default(),
        };
        nic.regs.reset()?;
        if let Err(error) = nic.regs.start(nic.rx.address(), nic.tx.address()) {
            if !nic.regs.stop() {
                core::mem::forget(nic);
            }
            return Err(error);
        }
        Ok(nic)
    }

    pub(super) fn mac(&self) -> [u8; 6] {
        self.regs.mac
    }

    pub(super) fn speed_mbps(&self) -> u16 {
        self.regs.speed()
    }

    pub(super) fn stop(&self) -> bool {
        self.regs.stop()
    }

    pub(super) fn rx_pending(&self) -> bool {
        self.rx.pending()
    }

    pub(super) fn drain(&mut self, consume: impl FnMut(&[u8])) {
        if let Some(tail) = self.rx.drain(&mut self.stats, consume) {
            self.regs.rx_tail(tail);
        }
    }

    pub(super) fn send(&mut self, frame: &[u8]) -> bool {
        if !self.tx.submit(frame, &mut self.stats) {
            return false;
        }
        self.regs.tx_tail(self.tx.tail());
        true
    }

    pub(super) fn send_burst(&mut self, submit: impl FnOnce(&mut dyn FnMut(&[u8]) -> bool)) {
        let mut pending = 0;
        submit(&mut |frame| {
            if !self.tx.submit(frame, &mut self.stats) {
                return false;
            }
            pending += 1;
            if pending == 16 {
                self.regs.tx_tail(self.tx.tail());
                pending = 0;
            }
            true
        });
        if pending > 0 {
            self.regs.tx_tail(self.tx.tail());
        }
    }
}
