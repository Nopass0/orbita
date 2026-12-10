//! Parse data-only Orbita keyboard layout packs. This is an SDK validator,
//! not a system registry or an input event API.

mod installed_index;
mod installed_store;
mod owned;
mod owned_registry;
mod registry;
pub use installed_index::{resolve as resolve_installed, ResolveIndexError};
pub use installed_store::{read_installed, InstalledPackError, InstalledStoreError};
pub use owned::{OwnedLayout, OwnedLayoutError, OwnedLayoutReadError};
pub use owned_registry::{OwnedRegistry, OwnedRegistryError};
pub use registry::{MAX_LAYOUTS, Registry, RegistryError};

pub use orbita_abi::keyboard_layout::{Layout, LayoutError, MAX_BYTES};
pub use orbita_abi::keyboard_layout::installed::{
    InstalledIndex, InstalledIndexError, InstalledPackPath, INSTALLED_INDEX_PATH,
    INSTALLED_PACK_DIRECTORY,
};

#[cfg(test)]
mod tests;
