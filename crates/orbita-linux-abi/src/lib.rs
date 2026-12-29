//! Linux x86-64 ABI state and desktop protocols. The system owns the
//! page tables and instruction entry. No host code is loaded from a guest.
#![cfg_attr(not(feature = "tools"), no_std)]
extern crate alloc;
#[cfg(all(test, not(feature = "tools")))]
extern crate std;

#[cfg(feature = "tools")]
use orbita_sdk::context;
#[cfg(not(feature = "tools"))]
mod context;
#[cfg(not(feature = "tools"))]
pub mod kernel;
#[cfg(any(test, feature = "tools"))]
use std::time;
#[cfg(not(any(test, feature = "tools")))]
mod time;
#[cfg(not(feature = "tools"))]
mod prelude {
    pub(crate) use alloc::{
        borrow::ToOwned,
        boxed::Box,
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };
}

fn entropy(bytes: &mut [u8]) -> Result<(), ()> {
    #[cfg(any(test, feature = "tools"))]
    return getrandom::fill(bytes).map_err(|_| ());
    #[cfg(not(any(test, feature = "tools")))]
    kernel::services()
        .filter(|s| (s.random)(bytes))
        .map(|_| ())
        .ok_or(())
}

// No application text is sent to the serial log by the kernel backend.
#[cfg(not(feature = "tools"))]
macro_rules! println {
    ($($arg:tt)*) => {{ let _ = core::format_args!($($arg)*); }};
}

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
pub mod profile;
/// Executable layout checks and checked program mappings.
pub mod image;
/// Sparse process address space, including its inactive fork snapshots.
pub mod memory;
/// System call routing and per-process resources.
pub mod runtime;
mod stack;
/// Private files and symlinks for one application tree.
pub mod store;
#[cfg(all(feature = "source-desktop", not(any(feature = "tools", target_os = "orbita"))))]
pub use store::desktop::{DesktopSystem, VOLUME_BYTES, VOLUME_SHA256};
#[cfg(all(feature = "source-desktop-volume", not(any(feature = "tools", target_os = "orbita"))))]
pub use store::desktop::volume::DesktopTransfer;
#[cfg(all(feature = "source-desktop-index", not(any(feature = "tools", target_os = "orbita"))))]
pub use store::desktop::index::{DesktopArchive, ARCHIVE_INDEX_BYTES, ARCHIVE_INDEX_SHA256};
#[cfg(feature = "tools")]
mod toolchain;
