#![no_std]

extern crate alloc;

mod model;
mod render;
#[doc(hidden)]
pub mod sdk_surfaces;
pub mod surface_boot_fixture;

pub use model::{BootSplash, DesktopConsoleSnapshot, DesktopScene};
pub use render::{DesktopRenderer, RedrawScope};
