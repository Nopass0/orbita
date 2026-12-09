//! Sized identities and records shared by the desktop registry and its adapters.

use core::num::{NonZeroU32, NonZeroU64};

/// A process identity including a lifetime, not a reusable PID by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    /// ID assigned to the process by the kernel.
    pub pid: NonZeroU32,
    /// Generation assigned at process creation; never taken from user input.
    pub instance: NonZeroU64,
}

/// Stable package key assigned by the desktop's package index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppKey(pub NonZeroU32);

/// Positive bounded client dimensions, not a framebuffer allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    width: u16,
    height: u16,
}

impl Size {
    /// Construct a width/height pair, each in 1..=8192 device pixels.
    /// Returns `None` for zero size or out-of-policy dimensions.
    pub const fn checked(width: u16, height: u16) -> Option<Self> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return None;
        }
        Some(Self { width, height })
    }

    /// Width in device pixels.
    pub const fn width(self) -> u16 { self.width }

    /// Height in device pixels.
    pub const fn height(self) -> u16 { self.height }
}

/// One lifetime-specific desktop window handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    pub(super) slot: u8,
    pub(super) generation: NonZeroU64,
}

/// Value recorded with a queued input event by the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStamp {
    pub(super) window: Handle,
    pub(super) epoch: u64,
}

/// A snapshot suitable for UI grouping and ownership checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// Exact handle; cannot accidentally name a reused slot.
    pub handle: Handle,
    /// Process lifetime that owns the window.
    pub owner: Owner,
    /// Package identity for dock grouping.
    pub app: AppKey,
    /// Current client size.
    pub size: Size,
}

/// Rejected operations leave existing windows unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No capacity remains in the whole registry.
    Full,
    /// The authenticated owner reached the per-process quota.
    OwnerLimit,
    /// No live record matches the supplied handle.
    StaleHandle,
    /// The handle belongs to a different process lifetime.
    WrongOwner,
    /// An identity counter exhausted; refuse new identities rather than reuse.
    Exhausted,
}
