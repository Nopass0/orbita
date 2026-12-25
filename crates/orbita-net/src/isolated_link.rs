//! Opt-in addressing for the disposable two-guest Orbita VM link.

use crate::Ipv4Address;

/// The two roles on one isolated VM link. No role is selected by default.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VmLinkRole {
    /// First guest (future server application).
    Server,
    /// Second guest (future desktop client).
    Client,
}

/// A malformed or ambiguous lab setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoleConfigError {
    /// A vm-net-role key exists but its value is not recognized.
    InvalidValue,
    /// The key appeared more than once, even with identical values.
    Duplicate,
}

impl VmLinkRole {
    /// Read the boot-only role from `/etc/orbita.conf`.
    /// Accepts only `vm-net-role=server` and `vm-net-role=client`,
    /// with surrounding whitespace allowed. Other keys are ignored.
    /// Missing returns `Ok(None)`; invalid or duplicate returns an error.
    pub fn parse_config(config: &str) -> Result<Option<Self>, RoleConfigError> {
        let mut found = None;
        for line in config.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            if key.trim() != "vm-net-role" {
                continue;
            }
            if found.is_some() {
                return Err(RoleConfigError::Duplicate);
            }
            found = Some(match value.trim() {
                "server" => Self::Server,
                "client" => Self::Client,
                _ => return Err(RoleConfigError::InvalidValue),
            });
        }
        Ok(found)
    }

    /// Return the role's address on the dedicated 10.77.0.0/24 segment.
    pub const fn address(self) -> Ipv4Address {
        let host = match self { Self::Server => 1, Self::Client => 2 };
        Ipv4Address::new([10, 77, 0, host])
    }

    /// Return the stable role identifier for test logs.
    pub const fn key(self) -> &'static str {
        match self { Self::Server => "server", Self::Client => "client" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_is_explicit_and_crlf_is_accepted() {
        assert_eq!(VmLinkRole::parse_config("hostname=test\n# vm-net-role=server\n"), Ok(None));
        assert_eq!(VmLinkRole::parse_config("vm-net-role = server\r\n"), Ok(Some(VmLinkRole::Server)));
        assert_eq!(VmLinkRole::parse_config("vm-net-role=client"), Ok(Some(VmLinkRole::Client)));
        assert_ne!(VmLinkRole::Server.address(), VmLinkRole::Client.address());
    }

    #[test]
    fn rejects_ambiguous_or_unrecognized_role() {
        assert_eq!(VmLinkRole::parse_config("vm-net-role=client\nvm-net-role=client"), Err(RoleConfigError::Duplicate));
        assert_eq!(VmLinkRole::parse_config("vm-net-role=10.77.0.8"), Err(RoleConfigError::InvalidValue));
        assert_eq!(VmLinkRole::parse_config("vm-net-role="), Err(RoleConfigError::InvalidValue));
    }
}
