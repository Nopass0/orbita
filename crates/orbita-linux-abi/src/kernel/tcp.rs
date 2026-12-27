//! Optional kernel TCP service passed by the owner at process creation.
//! The process holds private file descriptions, never native socket IDs.
//! Calls receive only checked kernel buffers and return positive errno values.
use crate::memory::Result;
use alloc::boxed::Box;
use core::net::SocketAddr;

#[cfg(any(test, feature = "desktop-network"))]
pub mod stack;

/// Start an outbound connection if the target is permitted by the owner.
/// Return the selected local address and one independently owned stream.
pub type Connect = fn(SocketAddr) -> Result<(SocketAddr, Box<dyn Stream>)>;

/// State of a nonblocking connection. An error is reported by the poll
/// itself. Reading EOF is independent of permission to write a response.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    /// SYN and SYN-ACK completed.
    pub connected: bool,
    /// Data can be read now.
    pub readable: bool,
    /// At least one byte can be sent now.
    pub writable: bool,
    /// The peer has finished sending.
    pub eof: bool,
    /// Out-of-band data is waiting.
    pub priority: bool,
}

/// A validated transport setting. Buffer sizes are real unscaled window
/// limits. Keepalive durations are expressed in seconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    /// Maximum unacknowledged application bytes.
    SendLimit(u16),
    /// Maximum number of unread application bytes.
    ReceiveLimit(u16),
    /// Deliver TCP urgent data in the ordinary receive queue.
    Inline(bool),
    /// Configure probes on an idle connection.
    Keepalive {
        /// Seconds without traffic before the first probe. Zero disables probes.
        idle: u32,
        /// Seconds between retries.
        interval: u32,
        /// Limit before declaring the peer unreachable.
        count: u8,
    },
}

/// An outbound stream in Orbita's network stack. All operations must return
/// immediately, including when a link is down or the TCP window is full.
/// Dropping the last object must retire the private connection.
pub trait Stream {
    /// Poll the handshake and data queues without consuming bytes.
    fn ready(&mut self) -> Result<Ready>;
    /// Return zero only for an empty request or end of stream. With
    /// `peek` leave the received bytes queued. EAGAIN is errno 11.
    fn read(&mut self, data: &mut [u8], peek: bool) -> Result<usize>;
    /// Accept a prefix, or return EAGAIN without queuing anything.
    fn write(&mut self, data: &[u8]) -> Result<usize>;
    /// Shut down either direction, or both.
    fn shutdown(&mut self, read: bool, write: bool) -> Result<()>;
    /// Change a buffer limit or the probe policy of this connection.
    fn configure(&mut self, setting: Setting) -> Result<()>;
    /// Apply TCP_NODELAY.
    fn nodelay(&mut self, value: bool) -> Result<()>;
}

/// A bounded, per-launch summary of IP discovery and connection attempts.
/// The caller receives counts and kernel errno values only.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Calls {
    /// IPv4 or IPv6 TCP socket creation requests.
    pub streams: u64,
    /// IPv4 or IPv6 datagram creation requests.
    pub datagrams: u64,
    /// Interface discovery through the routing socket family.
    pub netlink: u64,
    /// Network interface control requests.
    pub interfaces: u64,
    /// Attempts to connect an IP socket.
    pub connect: u64,
    /// Unsuccessful bind attempts on an IP socket.
    pub bind_errors: u64,
    /// Failed option lookups or updates on an IP socket.
    pub option_errors: u64,
    /// First eight distinct failed operations. The option value and the
    /// address of the caller's buffer never enter the diagnostics.
    pub rejected: [OptionError; 8],
    /// Latest error opening an IP stream.
    pub open_error: i32,
    /// Latest error starting a connection, excluding in-progress.
    pub connect_error: i32,
}

/// Aggregate diagnostics for a single socket option.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct OptionError {
    /// True for setsockopt, false for getsockopt.
    pub setting: bool,
    /// Socket, IP, TCP or IPv6 protocol level.
    pub level: u32,
    /// Option number within the protocol.
    pub name: u32,
    /// Positive Linux errno.
    pub errno: i32,
    /// Occurrences. A zero value marks an unused entry.
    pub count: u64,
}

impl Calls {
    pub(crate) fn rejected(&mut self, setting: bool, level: u32, name: u32, errno: i32) {
        self.option_errors = self.option_errors.saturating_add(1);
        for slot in &mut self.rejected {
            if slot.count == 0 {
                *slot = OptionError {
                    setting,
                    level,
                    name,
                    errno,
                    count: 1,
                };
                break;
            }
            if (slot.setting, slot.level, slot.name, slot.errno) == (setting, level, name, errno) {
                slot.count = slot.count.saturating_add(1);
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn error_log_is_bounded_and_still_counts_repeated_errors_after_overflow() {
        let mut stats = Calls::default();
        for name in 0..15 {
            stats.rejected(false, 1, name, 92);
        }
        stats.rejected(true, 1, 0, 92);
        stats.rejected(false, 1, 0, 22);
        stats.rejected(false, 1, 0, 92);
        assert_eq!(stats.option_errors, 18);
        assert_eq!(stats.rejected[0].count, 2);
        assert_eq!(stats.rejected[7].name, 7);
    }
}
