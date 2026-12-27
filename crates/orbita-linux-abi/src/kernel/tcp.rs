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
    /// Apply TCP_NODELAY.
    fn nodelay(&mut self, value: bool) -> Result<()>;
}
