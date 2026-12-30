//! Network authority belongs to the scheduler's current desktop job.
//! The launch command never becomes a guest argument. It creates a grant
//! which is discarded with the job, including on an early launch failure.
use super::{BRIDGE, Telegram, desktop, port};
use core::net::SocketAddr;
use orbita_linux_abi::kernel::tcp::stack::{Access, Event};
use orbita_net::NetworkStack;

pub(super) struct Network;

#[derive(Default, Clone, Copy)]
pub(in crate::abi::background) struct Grant {
    started: u64,
    connected: u64,
    sent: u64,
    received: u64,
    denied: u64,
}

// Separate from test-kit. Emit one per-owner total after the final slice.
// A closed input queue is no longer accessible through port(). Read only
// the grant on this task's installed bridge, then drop the lock before I/O.
#[cfg(feature = "desktop-usb-tcp-proof")]
pub(super) fn usb_closed() {
    let snapshot = BRIDGE.lock().as_ref()
        .and_then(|b| b.telegram_tcp.map(|g| (b.owner, g)));
    if let Some((pid, t)) = snapshot {
        super::log_line_fmt(format_args!(
            "usb-tcp: closed pid={pid} started={} connected={} sent={} received={} denied={}",
            t.started, t.connected, t.sent, t.received, t.denied
        ));
    }
}

impl Access for Network {
    fn apply<T>(op: impl FnOnce(&mut NetworkStack) -> Result<T, i32>) -> Result<T, i32> {
        if port(|b| b.telegram_tcp.is_some()) != Some(true) {
            return Err(13);
        }
        desktop::network(op)
    }

    fn allow(net: &NetworkStack, remote: SocketAddr) -> bool {
        Telegram::permits_tcp(net, remote)
    }

    fn count(event: Event) {
        port(|b| {
            let Some(t) = &mut b.telegram_tcp else {
                return;
            };
            let (total, n) = match event {
                Event::Started => (&mut t.started, 1),
                Event::Connected => (&mut t.connected, 1),
                Event::Sent(n) => (&mut t.sent, n as u64),
                Event::Received(n) => (&mut t.received, n as u64),
                Event::Denied => (&mut t.denied, 1),
            };
            *total = total.saturating_add(n);
        });
    }
}

pub(super) fn report(phase: &str, report: &mut super::Report) {
    // The close event may already have sealed the input queue. Snapshot
    // counters independently and release the bridge before serial I/O.
    let totals = BRIDGE.lock().as_ref().and_then(|b| b.telegram_tcp);
    if let Some(t) = totals {
        report.line(format_args!(
            "linux: Telegram tcp {phase} started={} connected={} sent={} received={} denied={}",
            t.started, t.connected, t.sent, t.received, t.denied
        ));
    }
}
