//! Connection management for the built-in Settings app. Only public
//! profile metadata and counters cross the host/UI boundary.
use super::FileSnapshot;
use alloc::{string::String, vec::Vec};

/// The caller can only select a named profile in the current home.
pub const DIRECTORY: &str = "/home/user/VPN";

/// Only the built-in UI can ask the host for the privileged controller.
pub struct Access(pub(crate) ());

/// Safe display name of one .conf file. Never accept a path from the UI.
pub fn profile_name(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    extension.eq_ignore_ascii_case("conf")
        && !stem.is_empty()
        && stem.len() <= 80
        && !stem.starts_with('.')
        && stem.trim() == stem
        && stem
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.' | '(' | ')'))
}

/// Redacted, read-only routing policy. No public, private or preshared key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Local interface address and prefix.
    pub address: String,
    /// Numeric IPv4 endpoint and port.
    pub endpoint: String,
    /// Canonical IPv4 prefixes for this peer.
    pub routes: Vec<String>,
    /// Canonical local rules, one target per entry. Never contains keys.
    pub rules: Vec<String>,
    /// Optional resolver reachable through this tunnel.
    pub dns: Option<String>,
    /// Maximum inner IPv4 datagram size.
    pub mtu: u16,
    /// Whether the selected routes cover the entire IPv4 address space.
    pub full: bool,
}

/// One explicit selection. A changed file or changed session requires
/// another preview before the privileged host will connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Session-local profile filename.
    pub name: String,
    /// File generation verified at selection time.
    pub file: FileSnapshot,
    /// Generation of the optional companion policy. A missing file and an
    /// empty one are different selections.
    pub rule_file: Option<FileSnapshot>,
    /// Login identity at selection, or None for automatic login.
    pub owner: Option<u32>,
    /// Visible routing decisions for this profile.
    pub policy: Summary,
}

/// Displayed state, independent of any particular backend's error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Handshake in progress.
    Connecting,
    /// The peer completed an authenticated handshake.
    Connected,
    /// Peer or link unavailable. The route policy remains installed.
    Waiting,
    /// A local failure stopped transport. No plaintext fallback.
    Blocked,
}

/// A lightweight status sample. Counters describe tunneled IPv4 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Session-local profile filename.
    pub name: String,
    /// Current authenticated link state.
    pub state: State,
    /// Number of inner bytes encrypted.
    pub sent: u64,
    /// Number of accepted inner bytes.
    pub received: u64,
    /// Elapsed milliseconds since a completed handshake.
    pub age_ms: Option<u64>,
    /// Visible routing decisions for this profile.
    pub policy: Summary,
}

/// Known user-correctable errors, never errors containing the profile text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Only an administrator can change the global route table.
    Access,
    /// The file or owner changed after selection.
    Changed,
    /// Cannot read a single regular file in the profile directory.
    File,
    /// File exceeds the profile size limit.
    Large,
    /// The requested profile feature is not supported.
    Unsupported,
    /// Malformed configuration.
    Invalid,
    /// Missing or malformed key material.
    Key,
    /// Private DNS policy is inconsistent with the routes.
    Dns,
    /// Invalid endpoint address or port.
    Endpoint,
    /// Invalid route list.
    Routes,
    /// The local rule is malformed or conflicts with another target.
    Rules,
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
    Port,
}

/// Session-bound controller. The host checks permissions for each operation.
pub trait Service {
    /// Whether the signed-in user can change machine-wide network routes.
    fn admin(&self) -> bool;
    /// Read a small badge without copying the profile name and routes.
    fn state(&self) -> Option<State> {
        self.current().map(|active| active.state)
    }
    /// Active connection, if any. No file I/O.
    fn current(&self) -> Option<Connection>;
    /// Only called when the user opens the profile folder.
    fn create_folder(&mut self) -> Result<(), Problem>;
    /// List profile names without loading any key material.
    fn profiles(&self) -> Result<Vec<String>, Problem>;
    /// Parse one explicit selection without changing any network routes.
    fn preview(&self, name: &str) -> Result<Profile, Problem>;
    /// Replace the local route exceptions for this exact selection.
    /// The host validates the complete policy before persisting anything.
    fn save_rules(&mut self, selection: &Profile, rules: &[String]) -> Result<Profile, Problem>;
    /// Activate exactly the profile and file generation shown above.
    fn connect(&mut self, selection: &Profile) -> Result<(), Problem>;
    /// Remove the profile and its routes after an explicit user gesture.
    fn disconnect(&mut self) -> Result<(), Problem>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_local_and_cannot_embed_control_or_direction_characters() {
        for name in [
            "Office 1.conf",
            "Учёба (2).CONF",
            "vpn.home.conf",
            "東京-01.conf",
        ] {
            assert!(profile_name(name));
        }
        for name in [
            ".hidden.conf",
            ".conf",
            "../Home.conf",
            "folders/file.conf",
            "C:\\vpn.conf",
            "vpn\n.conf",
            "file.conf~",
            "a\u{202e}b.conf",
            " vpn.conf",
            "vpn.conf.bak",
            "..conf",
        ] {
            assert!(!profile_name(name));
        }
    }
}
