//! Desktop-owned model for SDK window identity and lifecycle.
//!
//! The future syscall adapter must derive an owner from the current process
//! and a package key from trusted package metadata. This module is deliberately
//! not an ABI: the bounded event queue is internal, and no pointers, pixels
//! or input cross a privilege boundary here. The compositor remains unchanged.

mod input;
mod registry;
mod types;

pub use input::{InputEvent, InputRejection, MAX_PENDING_INPUT};
pub use registry::{Group, Registry, MAX_PER_OWNER, MAX_WINDOWS};
pub use types::{AppKey, Error, Handle, InputStamp, Owner, Size, Window};

#[cfg(test)]
mod tests;
