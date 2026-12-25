//! The mailbox transport is shared by KVM, WHP and the optional software CPU.
use super::{MTU, Port};
use orbita_proto::vm::{NET_RX, NET_RX_BUFFER, NET_STATUS, NET_TX, NET_TX_BUFFER};
use std::{io, ops::Range};

pub(crate) fn tx_range(value: u32) -> Option<Range<usize>> {
    let len = value as usize;
    if !(14..=MTU + 18).contains(&len) {
        return None;
    }
    let start = NET_TX_BUFFER as usize;
    Some(start..start + len)
}

pub(crate) struct Adapter {
    port: Option<Port>,
    tx_ok: bool,
    rx_len: usize,
}

impl Adapter {
    pub(crate) fn new(enabled: bool, host_loopback: bool) -> io::Result<Self> {
        let port = enabled.then(|| Port::open(host_loopback)).transpose()?;
        Ok(Self {
            port,
            tx_ok: false,
            rx_len: 0,
        })
    }

    pub(crate) fn is_present(&self) -> bool {
        self.port.is_some()
    }

    pub(crate) fn read(&mut self, port: u16) -> u32 {
        match port {
            NET_STATUS => self.port.as_mut().map_or(0, Port::status),
            NET_TX => u32::from(self.tx_ok),
            NET_RX => self.rx_len as u32,
            _ => 0,
        }
    }

    #[cfg(any(test, feature = "software"))]
    pub(crate) fn received(&self) -> Range<usize> {
        let start = NET_RX_BUFFER as usize;
        start..start + self.rx_len
    }

    pub(crate) fn write(&mut self, port: u16, value: u32, ram: &mut [u8]) {
        let Some(link) = self.port.as_mut() else {
            return;
        };
        match port {
            NET_TX => {
                self.tx_ok = tx_range(value)
                    .and_then(|r| ram.get(r))
                    .is_some_and(|packet| link.send(packet));
            }
            NET_RX => {
                self.rx_len = 0;
                if value == 1
                    && let Some(frame) = link.receive()
                {
                    let start = NET_RX_BUFFER as usize;
                    if let Some(out) = ram.get_mut(start..start + frame.len()) {
                        out.copy_from_slice(&frame);
                        self.rx_len = frame.len();
                    }
                }
            }
            _ => {}
        }
    }
}
