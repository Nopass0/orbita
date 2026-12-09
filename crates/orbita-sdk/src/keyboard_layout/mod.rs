//! Parse data-only Orbita keyboard layout packs. This is an SDK validator,
//! not a system registry or an input event API.

mod owned;
mod owned_registry;
mod registry;
pub use owned::{OwnedLayout, OwnedLayoutError, OwnedLayoutReadError};
pub use owned_registry::{OwnedRegistry, OwnedRegistryError};
pub use registry::{MAX_LAYOUTS, Registry, RegistryError};

pub use orbita_abi::keyboard_layout::{Layout, LayoutError, MAX_BYTES};

#[cfg(test)]
mod tests;
