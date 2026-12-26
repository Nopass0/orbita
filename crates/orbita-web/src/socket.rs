//! Events and limits shared by the browser and the native WSS transport.
use alloc::{string::String, vec::Vec};

/// Per-message bound before conversion to the script engine's wire format.
pub const MESSAGE_LIMIT: usize = 64 * 1024;
/// Simultaneous sockets allowed in one document.
pub const DOCUMENT_LIMIT: usize = 4;

/// A message to send from a single, validated browser document.
pub enum Send<'a> {
    /// One complete UTF-8 message.
    Text(&'a str),
    /// One complete binary message.
    Binary(&'a [u8]),
    /// Client close. An omitted code represents an empty close payload.
    Close(Option<u16>, &'a str),
}

/// One response from a socket. A transport error results in an abnormal close.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// HTTP upgrade and subprotocol validation succeeded.
    Open(String),
    /// Reassembled UTF-8 text.
    Text(String),
    /// Reassembled binary data.
    Binary(Vec<u8>),
    /// Peer close code and reason after the reply was sent.
    Closed(u16, String),
}
