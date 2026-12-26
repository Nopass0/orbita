//! Single-peer WireGuard client for the native IPv4 stack.
//!
//! This layer owns configuration and policy. The no_std WireGuard engine
//! owns the handshake, keys, replay checks, transport and session timers.
//! A profile never runs shell directives or changes the physical interface.

/// Verified provider links and subscription imports.
pub mod links;
mod profile;
mod routing;
pub use routing::{MAX_RULE_BYTES, Path, Rules};
pub use profile::{Config, Plan, Route};

/// Reject an overlong file before copying or parsing it.
pub const MAX_CONFIG: usize = 8192;

/// Non-sensitive errors suitable for the settings page. No source lines,
/// keys, packet contents or cryptographic error details are returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Malformed configuration.
    Invalid,
    /// File or route count exceeds the limit.
    TooLarge,
    /// The requested profile feature is not supported.
    Unsupported,
    /// A field was supplied more than once.
    Duplicate,
    /// Missing or malformed key material.
    Key,
    /// Invalid local interface address.
    Address,
    /// Invalid route list.
    Routes,
    /// Private DNS policy is inconsistent with the routes.
    Dns,
    /// Invalid endpoint address or port.
    Endpoint,
    /// Unsupported tunnel or physical MTU.
    Mtu,
    /// The wall clock is unavailable or invalid.
    Clock,
    /// No secure entropy available for the handshake.
    Random,
    /// Another profile is active.
    Busy,
    /// The physical link has no route to the peer.
    Offline,
    /// UDP listening port is in use.
    InUse,
}

/// Observable link status without key or packet details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Handshake in progress.
    Connecting,
    /// The peer completed an authenticated handshake.
    Connected,
    /// The profile is still active and captures its protected destinations.
    Waiting,
    /// A local error. Routes stay closed until explicitly disconnected.
    Blocked,
}

/// Snapshot. Only aggregate payload sizes are made available to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Current authenticated link state.
    pub state: State,
    /// Applied public network configuration.
    pub plan: Plan,
    /// Number of inner bytes encrypted.
    pub sent: u64,
    /// Number of accepted inner bytes.
    pub received: u64,
    /// Elapsed milliseconds since a completed handshake.
    pub handshake_age_ms: Option<u64>,
}
