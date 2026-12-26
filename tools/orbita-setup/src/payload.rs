//! Bind a setup loader to its exact two payloads. The loader itself must
//! be obtained by the user from a trusted build. This is not Secure Boot.
use crate::{Error, Result};
use sha2::{Digest, Sha256};

/// Upper bound used before reading any file into memory.
pub const MAX_IMAGE: usize = 64 * 1024 * 1024;
/// Size of the two length-prefixed SHA-256 descriptors and their magic.
pub const SIZE: usize = 16 + 2 * (4 + 32);
/// A hashed payload validated for one operation.
pub struct Verified<'a>(&'a [u8], Role);
impl<'a> Verified<'a> {
    /// Role checked against the embedded manifest.
    pub fn role(&self) -> Role {
        self.1
    }

    /// The exact checked bytes can be used for LoadImage or for the ESP.
    pub fn bytes(&self) -> &'a [u8] {
        self.0
    }
}
/// The two entries in the setup manifest, in stable order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Dedicated no-storage, no-persistence Live image.
    Demo,
    /// Installer-only disk-bound system payload.
    System,
}
impl Role {
    fn range(self) -> core::ops::Range<usize> {
        let from = if self == Self::Demo { 16 } else { 52 };
        from..from + 36
    }
}
/// Length bound and SHA-256 of both EFI images, stored inside the setup PE.
#[derive(Clone, Copy)]
pub struct Manifest(pub [u8; SIZE]);

impl Manifest {
    /// Return the exact required length before allocating or reading.
    pub fn length(&self, role: Role) -> Result<usize> {
        if &self.0[..16] != b"OrbitaSetup-v1\0\0" {
            return Err(Error::Payload);
        }
        let rec = &self.0[role.range()];
        let len = u32::from_le_bytes(rec[..4].try_into().unwrap()) as usize;
        (256..=MAX_IMAGE)
            .contains(&len)
            .then_some(len)
            .ok_or(Error::Payload)
    }
    /// Check only a single role, so demo never needs to open the system payload.
    pub fn check<'a>(&self, role: Role, bytes: &'a [u8]) -> Result<Verified<'a>> {
        if !x64_efi(bytes)
            || self.length(role)? != bytes.len()
            || self.0[role.range()][4..] != Sha256::digest(bytes)[..]
        {
            return Err(Error::Payload);
        }
        Ok(Verified(bytes, role))
    }
}

/// Require a PE32+ x86-64 EFI application, not a host executable or driver.
pub fn x64_efi(b: &[u8]) -> bool {
    if !(256..=MAX_IMAGE).contains(&b.len()) || !b.starts_with(b"MZ") {
        return false;
    }
    let at = u32::from_le_bytes(b[60..64].try_into().unwrap()) as usize;
    b.get(at..)
        .and_then(|rest| rest.get(..94))
        .is_some_and(|pe| {
            pe.starts_with(b"PE\0\0\x64\x86") && pe[24..26] == [11, 2] && pe[92..94] == [10, 0]
        })
}
